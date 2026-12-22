# Builds Atomic against glibc 2.35, so the result runs on Ubuntu 22.04, Debian 12 and newer.
FROM ubuntu:22.04
ARG RUST=1.100.1
ARG APPIMAGETOOL=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
ARG RUNTIME=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl desktop-file-utils file git librsvg2-bin pkg-config python3 squashfs-tools \
 && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST" --no-modify-path
# Pinned releases, checked before use. The runtime is the small program at the front of every AppImage.
RUN curl -fsSL -o /opt/appimagetool https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage \
 && curl -fsSL -o /opt/runtime https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 \
 && printf '%s  /opt/appimagetool\n%s  /opt/runtime\n' "$APPIMAGETOOL" "$RUNTIME" | sha256sum -c \
 && chmod +x /opt/appimagetool
