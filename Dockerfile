# kerpic container image: the web UI built with Node, embedded in the Rust binary,
# on a slim Debian with libheif (HEIC/AVIF) and a minimal ffmpeg (video thumbnails).
#
#   docker build -t kerpic:$(git describe --tags --always) .
#   docker build --target test .        # run the Rust and web tests instead
#
# The container serves on 0.0.0.0:7777 with its home in /data (created on first start).
# Run it as the user that should own the photos: --user 1000:100.

ARG RUST_VERSION=1.96
ARG DEBIAN=trixie

# --- web UI ------------------------------------------------------------------
FROM node:24-${DEBIAN}-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

# --- ffmpeg ------------------------------------------------------------------
# kerpic only grabs one frame of an MP4/MOV video as PNG (crates/media/src/decode/video.rs).
# Debian's ffmpeg package brings ~440 MB of libraries for that; this build has just the
# mov demuxer, the decoders phones use, the PNG encoder and the rotation filters
# (selected by ffmpeg itself), linked to Debian's libdav1d (AV1) and zlib. Other formats
# get no thumbnail, as without ffmpeg. Cached: rebuilt only when the version changes.
FROM rust:${RUST_VERSION}-slim-${DEBIAN} AS ffmpeg
ARG FFMPEG_VERSION=9.1
ARG FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
RUN apt-get update \
 && apt-get install -y --no-install-recommends make nasm pkg-config libdav1d-dev zlib1g-dev xz-utils \
 && rm -rf /var/lib/apt/lists/*
ADD --checksum=sha256:${FFMPEG_SHA256} https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz /tmp/ffmpeg.tar.xz
RUN mkdir /tmp/ffmpeg && tar -xJf /tmp/ffmpeg.tar.xz -C /tmp/ffmpeg --strip-components=1 \
 && cd /tmp/ffmpeg \
 && ./configure --disable-everything --disable-autodetect --disable-doc --disable-debug \
      --disable-network --disable-ffplay --disable-ffprobe --disable-avdevice \
      --enable-zlib --enable-libdav1d \
      --enable-protocol=file,pipe \
      --enable-demuxer=mov \
      --enable-decoder=h264,hevc,mpeg4,libdav1d \
      --enable-parser=h264,hevc,mpeg4video,av1 \
      --enable-encoder=png \
      --enable-muxer=image2pipe \
      --enable-filter=scale,format,transpose,hflip,vflip,rotate \
 && make -j"$(nproc)" ffmpeg \
 && strip ffmpeg \
 && install -m 755 ffmpeg /usr/local/bin/ffmpeg \
 && rm -rf /tmp/ffmpeg /tmp/ffmpeg.tar.xz

# --- Rust --------------------------------------------------------------------
FROM rust:${RUST_VERSION}-slim-${DEBIAN} AS rust
RUN apt-get update \
 && apt-get install -y --no-install-recommends pkg-config libheif-dev clang \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY --from=web /src/web/dist web/dist

# Web checks and tests (only built with --target test).
FROM web AS test-web
RUN npm run check && npm test

FROM rust AS test
RUN apt-get update \
 && apt-get install -y --no-install-recommends libheif-plugin-libde265 libheif-plugin-dav1d libdav1d7 \
 && rm -rf /var/lib/apt/lists/* \
 && rustup component add clippy
COPY --from=ffmpeg /usr/local/bin/ffmpeg /usr/local/bin/ffmpeg
COPY --from=test-web /src/web/package.json /tmp/web-tests-passed
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target,id=kerpic-target-test \
    cargo clippy --all-targets --locked -- -D warnings \
 && cargo test --locked

FROM rust AS build
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target,id=kerpic-target-release \
    cargo build --release --locked \
 && cp target/release/kerpic /usr/local/bin/kerpic

# --- runtime -----------------------------------------------------------------
FROM debian:${DEBIAN}-slim
# libheif needs decoder plugins: libde265 for HEIC (HEVC), dav1d for AVIF; libdav1d is
# also ffmpeg's AV1 decoder. tzdata: TZ sets the local time used for mtime-based capture
# times and trash/<date>.
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      libheif1 libheif-plugin-libde265 libheif-plugin-dav1d libdav1d7 tzdata \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir /data && chown 1000:100 /data
COPY --from=ffmpeg /usr/local/bin/ffmpeg /usr/local/bin/ffmpeg
COPY --from=build /usr/local/bin/kerpic /usr/local/bin/kerpic

ENV KERPIC_HOME=/data \
    KERPIC_ADDR=0.0.0.0:7777 \
    KERPIC_INIT=true \
    HOME=/tmp
USER 1000:100
VOLUME /data
EXPOSE 7777
STOPSIGNAL SIGTERM
ENTRYPOINT ["kerpic"]
CMD ["serve"]
