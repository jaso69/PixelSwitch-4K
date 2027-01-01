#!/usr/bin/env bash
# dist/pixelswitch_VERSIÓN_amd64.deb. Sirve para la versión de Ubuntu en la que se compila
# y las siguientes: para otra más antigua hay que compilarlo en ella.
# Fuera de Ubuntu se compila en un contenedor de la 26.04, con docker o podman.
#
#   scripts/deb.sh
#   sudo apt install ./dist/pixelswitch_VERSIÓN_amd64.deb
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "${1:-}" != --dentro ] && ! grep -q '^ID=ubuntu' /etc/os-release; then
    motor=$(command -v podman || command -v docker) || { echo "Hace falta docker o podman" >&2; exit 1; }
    "$motor" build -q --network host -t pixelswitch-ubuntu26.04 - < empaquetado/ubuntu.Dockerfile >/dev/null
    # Con el usuario de fuera, para que lo que se crea sea suyo.
    quien=(--user "$(id -u):$(id -g)")
    [[ $motor == *podman ]] && quien=(--userns keep-id)
    mkdir -p target/ubuntu2604
    exec "$motor" run --rm --network host "${quien[@]}" --security-opt label=disable -v "$PWD:/src" -w /src \
        -e HOME=/tmp -e CARGO_HOME=/src/target/ubuntu2604/cargo -e CARGO_TARGET_DIR=/src/target/ubuntu2604 -e CARGO_BUILD_JOBS \
        pixelswitch-ubuntu26.04 scripts/deb.sh --dentro
fi

version=$(scripts/version.sh)
arch=$(dpkg --print-architecture)
work=target/deb
root=$work/pixelswitch
rm -rf "$work"
scripts/instalar-en.sh "$root"

cat > "$root/usr/share/doc/pixelswitch/copyright" <<EOF
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: PixelSwitch 4K
Source: https://github.com/jaso69/PixelSwitch-4K

Files: *
Copyright: 2026 jaso69
License: GPL-3.0+
 El texto completo está en /usr/share/common-licenses/GPL-3.
 Las bibliotecas incluidas, en licencias-de-terceros.txt.
EOF

# Las bibliotecas enlazadas las deduce dpkg-shlibdeps; las que se cargan en marcha
# (Wayland, EGL, Vulkan, plugins de GStreamer) no las ve y van a mano.
mkdir -p "$work/shlibs/debian"
printf 'Source: pixelswitch\n\nPackage: pixelswitch\nArchitecture: any\n' > "$work/shlibs/debian/control"
libs=$(cd "$work/shlibs" && dpkg-shlibdeps -O "../pixelswitch/usr/bin/pixelswitch" | sed -n 's/^shlibs:Depends=//p')

mkdir -p "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<EOF
Package: pixelswitch
Version: $version
Architecture: $arch
Maintainer: jaso69 <47602096+jaso69@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $libs, libegl1, libwayland-client0, libwayland-egl1, libwayland-cursor0, libxkbcommon0, libvulkan1, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-libav, poppler-utils
Recommends: mesa-vulkan-drivers, gstreamer1.0-plugins-extra, gstreamer1.0-plugins-ugly, va-driver-all, avahi-daemon, libavahi-client3
Section: video
Priority: optional
Homepage: https://github.com/jaso69/PixelSwitch-4K
Description: software video switcher
 PixelSwitch 4K mixes capture cards, network streams, videos and images, and
 shows the program, auxiliaries or a multiview on each monitor.
 .
 PixelSwitch 4K mezcla capturadoras, señales de red, vídeos e imágenes, y saca
 el programa, los auxiliares o el multiview por cada monitor. Se maneja con su
 interfaz, en el mismo equipo o en otro, y desde otros sistemas por la red.
EOF
(cd "$root" && find usr -type f -print0 | sort -z | xargs -0 md5sum) > "$root/DEBIAN/md5sums"
chmod -R u=rwX,go=rX "$root"
mkdir -p dist
out=dist/pixelswitch_${version}_$arch.deb
dpkg-deb --root-owner-group --build "$root" "$out" >/dev/null
echo "$out: $(du -h "$out" | cut -f1)"
