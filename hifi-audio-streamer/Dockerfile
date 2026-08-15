# 🎧 HiFi Audio Streamer - Production Container Build
# Stage 1: Build Rust backend & DSP Wasm kernels
FROM rust:1.85-bookworm AS backend-builder

WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config \
    libasound2-dev \
    libssl-dev \
    curl \
    && rm -rf /var/lib/apt/lists/*

# Install wasm-bindgen
RUN cargo install wasm-bindgen-cli

COPY Cargo.toml Cargo.lock ./
COPY hifi-server ./hifi-server
COPY hifi-core ./hifi-core
COPY dsp-kernel ./dsp-kernel
COPY wasm-broadcaster ./wasm-broadcaster
COPY wasm-pcm-extractor ./wasm-pcm-extractor
COPY hifi-streamer-daemon ./hifi-streamer-daemon
COPY hifi-streamer-desktop ./hifi-streamer-desktop
COPY vendor ./vendor
COPY native-receiver/rust-core ./native-receiver/rust-core

RUN cargo build --release --manifest-path hifi-server/Cargo.toml

# Stage 2: Build Node.js & Vite Web assets
FROM node:22-bookworm-slim AS frontend-builder

WORKDIR /app
COPY package*.json tsconfig.json vite.config.ts ./
RUN npm ci

COPY src ./src
COPY public ./public
COPY scripts ./scripts

RUN npm run build:vite

# Stage 3: Runtime container
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    libasound2 \
    libssl3 \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

COPY --from=backend-builder /app/target/release/hifi-server /usr/local/bin/hifi-server
COPY --from=frontend-builder /app/dist /app/dist
COPY --from=frontend-builder /app/public /app/public
COPY Caddyfile /app/Caddyfile
COPY cert.pem /app/cert.pem
COPY key.pem /app/key.pem

EXPOSE 3000 3001 4433/udp 41234/udp

ENV PORT=3001
ENV PUBLIC_PORT=3000
ENV PUBLIC_SCHEME=https

CMD ["hifi-server"]
