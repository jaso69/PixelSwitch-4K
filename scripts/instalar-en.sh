#!/usr/bin/env bash
# Compila y deja en una carpeta lo que llevan los dos paquetes. Lo usan deb.sh y rpm.sh.
#
#   scripts/instalar-en.sh CARPETA
set -euo pipefail
root=$(realpath -m "$1")
cd "$(dirname "$0")/.."
cargo build --release --locked -p pixelswitch-ui
install -Dm755 "${CARGO_TARGET_DIR:-target}/release/pixelswitch" "$root/usr/bin/pixelswitch"
strip "$root/usr/bin/pixelswitch"
install -Dm644 empaquetado/pixelswitch.desktop -t "$root/usr/share/applications"
install -Dm644 empaquetado/pixelswitch.svg -t "$root/usr/share/icons/hicolor/scalable/apps"
install -Dm644 empaquetado/io.github.jaso69.pixelswitch.metainfo.xml -t "$root/usr/share/metainfo"
install -Dm644 empaquetado/60-pixelswitch.rules -t "$root/usr/lib/udev/rules.d"
install -Dm644 README.md -t "$root/usr/share/doc/pixelswitch"
python3 scripts/licencias.py > "$root/usr/share/doc/pixelswitch/licencias-de-terceros.txt"
