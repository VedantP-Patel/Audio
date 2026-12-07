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
COPY wasm-pcm-extractor ./wasm-pcm-extractor
COPY hifi-streamer-desktop ./hifi-streamer-desktop
COPY latency-probe ./latency-probe
COPY native-receiver/rust-core ./native-receiver/rust-core
COPY scripts ./scripts
COPY public ./public

RUN cargo build --release --manifest-path hifi-server/Cargo.toml

COPY package*.json tsconfig.json vite.config.ts ./
COPY src ./src
RUN npm ci && npm run build

# Stage 2: Runtime
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    libasound2 \
    libssl3 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --shell /usr/sbin/nologin hifi

WORKDIR /app

COPY --from=backend-builder /app/target/release/hifi-server /usr/local/bin/hifi-server
COPY --from=backend-builder /app/dist /app/dist

# Note: `hifi-server` serves STATIC_DIR (`/app/dist`) directly without a reverse proxy.
# Mount `cert.pem`/`key.pem` read-only if enabling WebTransport over HTTP/3.
EXPOSE 3000 4433/udp 41234/udp

ENV PORT=3000 \
    PUBLIC_PORT=3000 \
    PUBLIC_SCHEME=https \
    STATIC_DIR=/app/dist \
    TLS_CERT_PATH=/app/certs/cert.pem \
    TLS_KEY_PATH=/app/certs/key.pem

USER hifi

CMD ["hifi-server"]
