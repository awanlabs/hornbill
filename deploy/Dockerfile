# syntax=docker/dockerfile:1
#
# One image for every Rust role. HORNBILL_ROLE=server|media|render picks the
# binary (see entrypoint.sh). The ml worker (Python) has its own image.
#
#   docker build -f deploy/Dockerfile -t hornbill .                       # server, media
#   docker build -f deploy/Dockerfile --target render -t hornbill-render .  # + Chromium

FROM rust:1.100-bookworm AS chef
# Builds use the toolchain that ships in this image
RUN cargo install cargo-chef --locked
WORKDIR /src

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /src/recipe.json recipe.json
# Cache dependency builds separately from source changes.
RUN cargo chef cook --release --recipe-path recipe.json \
    --package hornbill-server --package hornbill-media --package hornbill-render --package hornbill-ml
COPY . .
# Queries are checked against the committed .sqlx cache; no database needed.
ENV SQLX_OFFLINE=true
RUN cargo build --release --locked \
    --package hornbill-server --package hornbill-media --package hornbill-render --package hornbill-ml

FROM debian:bookworm-slim AS runtime-base
# ffmpeg/ffprobe: run by the media and render workers as child processes
# (ADR-009). Debian's build is GPL; it is invoked, never linked, so Hornbill's
# own code stays Apache-2.0. The server role carries it unused (ADR-004).
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tini ffmpeg \
    && rm -rf /var/lib/apt/lists/*
RUN useradd --system --uid 10001 --home-dir /data hornbill \
    && mkdir -p /data && chown hornbill:hornbill /data
COPY --from=builder /src/target/release/hornbill-server /src/target/release/hornbill-media /src/target/release/hornbill-render /src/target/release/hornbill-ml /usr/local/bin/
COPY deploy/entrypoint.sh /usr/local/bin/hornbill-entrypoint

USER hornbill
ENV HORNBILL_STORAGE_ROOT=/data \
    HORNBILL_BIND=0.0.0.0:3283 \
    HORNBILL_LOG_FORMAT=json
VOLUME ["/data"]
EXPOSE 3283
ENTRYPOINT ["tini", "--", "hornbill-entrypoint"]

# hornbill-render: the Rust image plus Chromium for the chrome render engine
# (headless Chromium runs the editor's renderer). Build with --target render.
FROM runtime-base AS render
USER root
# Fonts so text renders the same as in a desktop browser (web fonts still
# load from the network as in the editor).
RUN apt-get update \
    && apt-get install -y --no-install-recommends chromium fonts-liberation fonts-noto-core fonts-noto-color-emoji \
    && rm -rf /var/lib/apt/lists/*
USER hornbill
ENV HORNBILL_ROLE=render \
    HORNBILL_CHROME=chromium

# Default target (last stage): server, media worker, and render without Chromium.
FROM runtime-base AS runtime
