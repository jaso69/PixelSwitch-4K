# Lo necesario para compilar PixelSwitch 4K y su .rpm (lo usa scripts/rpm.sh).
ARG FEDORA=44
FROM registry.fedoraproject.org/fedora:${FEDORA}
RUN dnf -y --setopt=install_weak_deps=False install \
      cargo rust gcc rpm-build python3 pkgconf-pkg-config \
      gstreamer1-devel gstreamer1-plugins-base-devel \
      wayland-devel libxkbcommon-devel mesa-libEGL-devel alsa-lib-devel systemd-devel \
      desktop-file-utils libappstream-glib \
 && dnf clean all && cargo --version
