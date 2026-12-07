# HiFi Audio Streamer — production container build.
#
# Three stages: one builder that produces both the server binary and the three
# feature-detected Wasm DSP bundles, a Node stage that builds the frontend
# against those bundles, and a slim runtime.
#
# Stage 1: Rust backend + DSP Wasm kernels
FROM rust:1-bookworm AS backend-builder

WORKDIR /app

# Node is needed here (not just in the frontend stage) because
# `scripts/build-wasm.js` is what knows how to emit the scalar / +simd128 /
# +relaxed-simd triple and share one wasm-bindgen glue between them. Building
# the bundles by hand in the Dockerfile would drift from that script.
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config \
    cmake \
    libopus-dev \
    libasound2-dev \
    libssl-dev \
    curl \
    ca-certificates \
    gnupg \
    && curl -fsSL https://deb.nodesource.com/setup_22.x | bash - \
    && apt-get install -y --no-install-recommends nodejs \
    && rm -rf /var/lib/apt/lists/*

# Pinned to the version in Cargo.lock: wasm-bindgen refuses to run against glue
# produced by a different CLI version, and an unpinned `cargo install` silently
# floats the whole frontend onto a newer ABI.
RUN rustup target add wasm32-unknown-unknown \
    && cargo install wasm-bindgen-cli --version 0.2.130 --locked

COPY Cargo.toml Cargo.lock ./
COPY .cargo ./.cargo
COPY hifi-server ./hifi-server
COPY hifi-core ./hifi-core
COPY dsp-kernel ./dsp-kernel
COPY wasm-broadcaster ./wasm-broadcaster
COPY wasm-pcm-extractor ./wasm-pcm-extractor
COPY hifi-streamer-desktop ./hifi-streamer-desktop
COPY latency-probe ./latency-probe
COPY vendor ./vendor
COPY native-receiver/rust-core ./native-receiver/rust-core
COPY scripts ./scripts
COPY public ./public

RUN cargo build --release --manifest-path hifi-server/Cargo.toml
RUN node scripts/build-wasm.js

# Stage 2: Node.js & Vite web assets
FROM node:22-bookworm-slim AS frontend-builder

WORKDIR /app
COPY package*.json tsconfig.json vite.config.ts ./
RUN npm ci

COPY src ./src
COPY public ./public
COPY scripts ./scripts

# Take the Wasm artifacts from the builder rather than whatever happened to be
# committed under public/: the frontend loader feature-detects between the three
# bundles, so all three have to come from the same compile as the glue.
COPY --from=backend-builder /app/public/dsp-kernel.wasm \
     /app/public/dsp-kernel.simd.wasm \
     /app/public/dsp-kernel.relaxed.wasm \
     /app/public/dsp-kernel_bg.wasm \
     /app/public/dsp-kernel.js \
     /app/public/dsp-kernel.mjs \
     /app/public/dsp-kernel.d.ts \
     ./public/
COPY --from=backend-builder /app/src/dsp ./src/dsp

RUN npm run build:worklets && npm run build:vite

# Stage 3: Runtime
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    libasound2 \
    libssl3 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --shell /usr/sbin/nologin hifi

WORKDIR /app

COPY --from=backend-builder /app/target/release/hifi-server /usr/local/bin/hifi-server
COPY --from=frontend-builder /app/dist /app/dist

# No Caddyfile and no cert.pem/key.pem are copied in.
#   * Caddy was never installed in this image, and its config reverse-proxied to
#     the Vite dev server on :5173 — nothing that exists in production. The Rust
#     server serves the static tree itself.
#   * Baking a TLS private key into an image layer leaks it to anyone who can
#     pull the image. Mount the pair read-only instead (see docker-compose.yml)
#     and point TLS_CERT_PATH / TLS_KEY_PATH at it; WebTransport degrades
#     gracefully with a warning when they are absent.
EXPOSE 3000 4433/udp 41234/udp

ENV PORT=3000 \
    PUBLIC_PORT=3000 \
    PUBLIC_SCHEME=https \
    STATIC_DIR=/app/dist \
    TLS_CERT_PATH=/app/certs/cert.pem \
    TLS_KEY_PATH=/app/certs/key.pem

USER hifi

CMD ["hifi-server"]
