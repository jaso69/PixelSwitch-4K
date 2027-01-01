# Lo necesario para compilar PixelSwitch 4K y su .deb (lo usa scripts/deb.sh fuera de Ubuntu).
# El Rust de Ubuntu 26.04 es el 1.93 y hay bibliotecas que piden el 1.96: se pone con rustup.
ARG VERSION=26.04
FROM docker.io/library/ubuntu:${VERSION}
ENV RUSTUP_HOME=/opt/rustup RUSTUP_TOOLCHAIN=1.96.0
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      rustup build-essential pkg-config dpkg-dev python3 ca-certificates \
      libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
      libwayland-dev libxkbcommon-dev libegl-dev libasound2-dev libudev-dev \
 && rm -rf /var/lib/apt/lists/* \
 && rustup toolchain install 1.96.0 --profile minimal && chmod -R a+rX /opt/rustup && cargo --version
