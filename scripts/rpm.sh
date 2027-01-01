#!/usr/bin/env bash
# dist/pixelswitch-VERSIÓN-1.fcNN.x86_64.rpm, compilado dentro de un contenedor de Fedora:
# funciona desde cualquier Linux con docker o podman.
#
#   scripts/rpm.sh          # para Fedora 44 y siguientes
#   scripts/rpm.sh 45       # compilado en otra
#   sudo dnf install ./dist/pixelswitch-VERSIÓN-1.fc44.x86_64.rpm
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "${1:-}" != --dentro ]; then
    fedora=${1:-44}
    motor=$(command -v podman || command -v docker) || { echo "Hace falta docker o podman" >&2; exit 1; }
    "$motor" build -q --network host -t "pixelswitch-fedora$fedora" --build-arg "FEDORA=$fedora" - < empaquetado/fedora.Dockerfile >/dev/null
    # Con el usuario de fuera, para que lo que se crea sea suyo.
    quien=(--user "$(id -u):$(id -g)")
    [[ $motor == *podman ]] && quien=(--userns keep-id)
    mkdir -p "target/fedora$fedora"
    exec "$motor" run --rm --network host "${quien[@]}" --security-opt label=disable -v "$PWD:/src" -w /src \
        -e HOME=/tmp -e "CARGO_HOME=/src/target/fedora$fedora/cargo" -e "CARGO_TARGET_DIR=/src/target/fedora$fedora" \
        "pixelswitch-fedora$fedora" scripts/rpm.sh --dentro
fi

version=$(scripts/version.sh)
top=$CARGO_TARGET_DIR/rpm
rm -rf "$top"
mkdir -p "$top" dist
scripts/instalar-en.sh "$top/stage"
desktop-file-validate "$top/stage/usr/share/applications/pixelswitch.desktop"
cp LICENSE "$top/"

# Las bibliotecas enlazadas las deduce rpmbuild; las que se cargan en marcha van a mano.
# H.264 y H.265 vienen de RPM Fusion, que cada equipo activa si quiere: solo se recomiendan.
cat > "$top/pixelswitch.spec" <<EOF
%global debug_package %{nil}
%global __strip /bin/true
Name:           pixelswitch
Version:        $version
Release:        1%{?dist}
Summary:        Software video switcher
Summary(es):    Mesa de mezclas de vídeo por software
License:        GPL-3.0-or-later
URL:            https://github.com/jaso69/PixelSwitch-4K
Requires:       libglvnd-egl libwayland-client libwayland-egl libwayland-cursor libxkbcommon
Requires:       vulkan-loader hicolor-icon-theme poppler-utils
Requires:       gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugins-bad-free-extras
Recommends:     mesa-vulkan-drivers gstreamer1-plugin-libav gstreamer1-plugin-openh264
Recommends:     gstreamer1-plugins-bad-freeworld gstreamer1-plugins-ugly
Recommends:     avahi avahi-libs

%description
PixelSwitch 4K mixes capture cards, network streams, videos and images, and
shows the program, auxiliaries or a multiview on each monitor.

%description -l es
PixelSwitch 4K mezcla capturadoras, señales de red, vídeos e imágenes, y saca
el programa, los auxiliares o el multiview por cada monitor. Se maneja con su
interfaz, en el mismo equipo o en otro, y desde otros sistemas por la red.

%install
cp -a $top/stage/. %{buildroot}/
install -Dm644 $top/LICENSE %{buildroot}/usr/share/licenses/pixelswitch/LICENSE

%files
%license /usr/share/licenses/pixelswitch/LICENSE
%doc /usr/share/doc/pixelswitch
/usr/bin/pixelswitch
/usr/lib/udev/rules.d/60-pixelswitch.rules
/usr/share/applications/pixelswitch.desktop
/usr/share/icons/hicolor/scalable/apps/pixelswitch.svg
/usr/share/metainfo/io.github.jaso69.pixelswitch.metainfo.xml
EOF
rpmbuild -bb --quiet --define "_topdir $top" "$top/pixelswitch.spec"
for f in "$top"/RPMS/*/*.rpm; do
    cp "$f" dist/
    echo "dist/$(basename "$f"): $(du -h "$f" | cut -f1)"
done
