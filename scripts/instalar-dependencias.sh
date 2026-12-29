#!/usr/bin/env bash
# Dependencias de PixelSwitch 4K en Ubuntu/Debian. Uso: pkexec "$PWD/scripts/instalar-dependencias.sh"
# Rust va aparte: https://rustup.rs
set -euo pipefail
apt-get update
apt-get install -y \
  build-essential pkg-config \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  libwayland-dev libxkbcommon-dev libegl-dev libasound2-dev libudev-dev \
  gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
  gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav \
  libvulkan1 mesa-vulkan-drivers vulkan-tools \
  intel-media-va-driver v4l-utils poppler-utils
echo "OK: dependencias instaladas"
