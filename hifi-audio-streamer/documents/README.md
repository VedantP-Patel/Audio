# 🎧 HiFi Audio Streamer v9.0.0 — Studio & Native Edition

> Stream **uncompressed, bit-perfect studio audio** from your PC to any phone, laptop, or Android device over your local network — with **< 1.5 ms to 5 ms** glass-to-glass latency.

---

## 📋 Table of Contents

1. [What Is This?](#-what-is-this)
2. [Architecture At a Glance](#-architecture-at-a-glance)
3. [Prerequisites](#-prerequisites)
4. [Quick Start — One Command](#-quick-start--one-command-recommended)
5. [Manual Step-by-Step Setup](#-manual-step-by-step-setup)
   - [Step 1: Build WebAssembly Bundles](#step-1-build-webassembly-bundles)
   - [Step 2: Start the Rust Server](#step-2-start-the-rust-signaling--webtransport-server)
   - [Step 3: Start the Frontend (Vite)](#step-3-start-the-vite-dev-server)
   - [Step 4: Start Caddy HTTPS Proxy](#step-4-start-caddy-https-proxy)
   - [Step 5: Open the Web Broadcaster](#step-5-open-the-broadcaster)
   - [Step 6: Desktop Native App (Optional)](#step-6-optional--native-desktop-broadcaster-tauri)
   - [Step 7: Android Native App (Optional)](#step-7-optional--android-native-app-aaudio)
6. [How Receivers Connect](#-how-receivers-connect)
7. [Latency Presets Explained](#-latency-presets-explained)
8. [Port Reference](#-port-reference)
9. [Component Status](#-component-status-matrix)
10. [Developer Commands](#-developer-commands)
11. [Troubleshooting](#-troubleshooting)

---

## 🌟 What Is This?

HiFi Audio Streamer captures your PC's system audio and streams it wirelessly to any secondary device on your local network. Unlike Bluetooth, it uses no compression and introduces no more than 1.5–5 ms of latency.

| Transport Tier | Who Uses It | Latency |
|:---|:---|:---|
| **Native UDP + Oboe AAudio** | Android Native App | < 1.5 ms |
| **HTTP/3 WebTransport (QUIC)** | Chrome / Edge browsers | ~2–4 ms |
| **WebRTC DataChannel** | All browsers (incl. Safari) | ~3–6 ms |
| **WebSocket TCP Fallback** | Blocked networks / firewalls | ~5–15 ms |

---

## 🏗️ Architecture At a Glance

```
Your PC
  └── [WASAPI / AudioWorklet] — captures system audio
        └── [Rust WASM Broadcaster Engine] — zero-GC audio pipeline
              └── [Caddy HTTPS Proxy :3000]
                    ├── [Rust Axum Server :3001] ─── Signaling WebSocket, REST API
                    │     └── [wtransport QUIC :4433] ─── HTTP/3 raw UDP datagrams
                    └── [Vite Dev Server :5173] ─── Web UI (Glassmorphism)

Receivers:
  ├── Chrome/Edge Browser → WebTransport QUIC datagram stream
  ├── Safari/Firefox      → WebRTC DataChannel (WASM Sinc ASRC)
  └── Android App         → Raw UDP + Oboe AAudio Exclusive Mode DAC
```

---

## 🛠️ Prerequisites

Make sure the following are installed before you begin:

| Tool | Purpose | Install |
|:---|:---|:---|
| **Rust (stable)** | Compile Rust server + WASM | `winget install Rustlang.Rustup` then `rustup update stable` |
| **wasm-pack / wasm-bindgen-cli** | Build WASM bundles | `cargo install wasm-bindgen-cli` |
| **Node.js ≥ 20** | Build frontend + run tests | `winget install OpenJS.NodeJS` |
| **Caddy v2** | HTTPS proxy (required for SharedArrayBuffer & WebTransport) | [caddyserver.com/download](https://caddyserver.com/download) — add to PATH |
| **Android Studio** *(optional)* | Build & run the Android app | [developer.android.com](https://developer.android.com/studio) |
| **Android NDK 28.x** *(optional)* | Compile Rust JNI for Android | Install via Android Studio SDK Manager |
| **cargo-ndk** *(optional)* | Cross-compile Rust for Android targets | `cargo install cargo-ndk` |

> **Note on TLS:** The HTTPS/WebTransport setup requires `cert.pem` and `key.pem` in the project root. These are already pre-generated in this repository for local use. If they expire, regenerate with: `openssl req -x509 -newkey rsa:2048 -keyout key.pem -out cert.pem -days 3650 -nodes -subj "/CN=localhost"`

---

## ⚡ Quick Start — One Command (Recommended)

This single PowerShell script handles everything: kills old processes, builds the frontend, starts the Rust server, boots Caddy HTTPS, and launches the Tauri desktop app.

```powershell
# Run from the project root
powershell -ExecutionPolicy Bypass -File .\start-hifi-v2.ps1
```

**What it does (in order):**
1. Kills any stale `caddy`, `hifi-server`, `node`, or `cargo` processes.
2. Runs `npm run build:vite` to rebuild the frontend bundle.
3. Starts the Rust server (`cargo run --release --manifest-path hifi-server\Cargo.toml`) on port `3001`.
4. Starts the Vite dev server on port `5173`.
5. Starts Caddy HTTPS proxy on port `3000` (TLS via `cert.pem`/`key.pem`).
6. Launches the Tauri Desktop Native Broadcaster app.
7. Waits for health checks to pass, then opens `https://localhost:3000/broadcaster.html` automatically.

**Press `Ctrl+C` to gracefully shut down all services.**

---

## 🔧 Manual Step-by-Step Setup

Use this if you want to start services individually (e.g. for debugging).

### Step 1: Build WebAssembly Bundles

You must build the Wasm bundles **before** starting the server for the first time, or after any Rust DSP/WASM changes.

```powershell
# Install npm dependencies first (one-time)
npm install

# Build the DSP Kernel (3 bundles: scalar / simd / relaxed-simd)
npm run build:wasm
# Output: public/dsp-kernel.wasm  public/dsp-kernel.simd.wasm  public/dsp-kernel.relaxed.wasm

# Build the Rust WASM Broadcaster Engine
node scripts/build-wasm-broadcaster.js
# Output: public/wasm-broadcaster/wasm-broadcaster.js + wasm-broadcaster_bg.wasm
```

> ⏱️ First build takes ~2–4 minutes to compile all Rust crates. Subsequent incremental builds are under 10 seconds.

---

### Step 2: Start the Rust Signaling & WebTransport Server

The Rust server handles WebSocket signaling, REST APIs, HTTP/3 WebTransport (QUIC on UDP port `4433`), and native UDP relay for Android.

```powershell
cargo run --release --manifest-path hifi-server\Cargo.toml
```

You should see output like:
```
── Starting HiFi Rust Async Server v9.0.0 ──
✔ UDP Multicast broadcast engine running on 239.255.0.1:41234 (DSCP 0xB8 Voice QoS)
✔ HTTP/3 WebTransport (QUIC) Engine listening on UDP port 4433
✔ HiFi Rust Async Server listening on http://0.0.0.0:3001
✔ TCP_NODELAY enabled, 1MB Socket Buffers tuned, COOP/COEP headers injected.
✔ UDP Ping & Audio Relay Listener spawned on port 41234 on REAL-TIME Thread.
```

> **Note:** If `cert.pem`/`key.pem` are not found, WebTransport starts in graceful disabled mode. The server continues running normally; only QUIC is unavailable.

---

### Step 3: Start the Vite Dev Server

In a second terminal:

```powershell
npx vite --host 127.0.0.1
```

This serves the TypeScript frontend on `http://127.0.0.1:5173`. You should not open this URL directly — Caddy (Step 4) proxies it with HTTPS.

---

### Step 4: Start Caddy HTTPS Proxy

In a third terminal:

```powershell
caddy run --config Caddyfile
```

Caddy listens on:
- `https://0.0.0.0:3000` — main HTTPS endpoint (with your `cert.pem`/`key.pem`)
- `http://0.0.0.0:3002` — optional HTTP fallback (no TLS, no SharedArrayBuffer)

The `Caddyfile` routes:
- `/socket.io/*` and `/api/*` → Rust server at `127.0.0.1:3001`
- Everything else → Vite dev server at `127.0.0.1:5173`

> **Why is Caddy required?**  
> The browser requires HTTPS for `SharedArrayBuffer` (used by the WASM Broadcaster for zero-copy audio buffers) and for `WebTransport` (HTTP/3). Caddy provides a TLS termination layer so both work correctly.

---

### Step 5: Open the Broadcaster

Once all three processes are running, open the Web Broadcaster console in your browser:

```
https://localhost:3000/broadcaster.html
```

> ⚠️ Your browser will show a certificate warning because `cert.pem` is self-signed. Click **Advanced → Proceed** (or **Accept Risk**). This only needs to be done once per browser session.

The broadcaster will automatically:
1. Initialize the Rust WASM Engine in the background.
2. Request screen/audio capture permission.
3. Register with the Rust server and generate a **6-digit Room PIN**.
4. Display a **QR code** that receivers can scan to connect instantly.

---

### Step 6: (Optional) Native Desktop Broadcaster (Tauri)

The Tauri app uses WASAPI Loopback to capture system audio natively, completely bypassing browser sandbox overhead for the lowest possible broadcaster latency.

```powershell
cd hifi-streamer-desktop

# First run (installs Rust/Tauri dependencies):
cargo build --release

# Launch app (connects to the already-running server at http://localhost:3002):
cargo run --release
```

> **Inside the Tauri app:** Enable the **🚀 Native Desktop Bypass (WASAPI)** toggle before clicking Start.

---

### Step 7: (Optional) Android Native App (AAudio)

The Android app uses Oboe AAudio in Exclusive Mode, bypassing the Android audio mixer entirely for < 1.5 ms hardware-level latency.

**7a. Build the Rust JNI library:**
```powershell
# From the project root:
powershell -ExecutionPolicy Bypass -File .\native-receiver\build_rust_android.ps1
```

This compiles `native-receiver/rust-core` for `arm64-v8a`, `armeabi-v7a`, and `x86_64`, and copies the resulting `.so` files plus `libc++_shared.so` into `native-receiver/app/src/main/jniLibs/`.

> **Requirement:** Android NDK 28.x must be installed at `C:\Users\<you>\AppData\Local\Android\Sdk\ndk\28.x.x`. Install it from Android Studio → SDK Manager → SDK Tools.

**7b. Build and run the Android app:**
```
1. Open Android Studio
2. File → Open → select d:\Audio\hifi-audio-streamer\native-receiver\
3. Connect your Android phone via USB and enable USB Debugging
4. Click Run ▶
5. In the app → Listen Now tab → enter the broadcaster's IP address
6. Tap ▶ Connect Lossless Stream
```

---

## 📱 How Receivers Connect

Once the broadcaster is running and showing a PIN:

| Receiver Type | How to Connect |
|:---|:---|
| **Web Browser (same PC)** | Open `https://localhost:3000` — enter PIN or scan QR |
| **Web Browser (another device on LAN)** | Open `https://192.168.x.x:3000` — accept cert warning — enter PIN |
| **Android Native App** | Open app → enter broadcaster IP → tap Connect |
| **Direct IP** | Any browser → `https://<broadcaster-ip>:3000/?pin=XXXXXX` |

---

## ⏱️ Latency Presets Explained

Select the preset in the receiver UI under **Audio Buffer**:

| Preset | End-to-End Latency | Best For |
|:---|:---|:---|
| **INSTANT** | ~1.5–2 ms | Wired Ethernet, competitive gaming |
| **ESPORTS** | ~3.5–4.5 ms | 5 GHz Wi-Fi 6, fast FPS/MOBA |
| **STUDIO** *(default)* | ~5–6 ms | Hi-Fi music, studio monitoring |
| **DOUBLE BUFFER** | ~10–12 ms | Congested Wi-Fi, weak signal |
| **BLUETOOTH** | ~200 ms | Compensates for BT hardware buffer |

---

## 🔌 Port Reference

| Port | Protocol | Purpose |
|:---|:---|:---|
| `3000` | HTTPS/WSS | Main public endpoint (Caddy TLS proxy) |
| `3001` | HTTP/WS | Internal Rust Axum server (Caddy backend) |
| `3002` | HTTP | Plain HTTP fallback (no SharedArrayBuffer) |
| `4433` | UDP/QUIC | HTTP/3 WebTransport datagram stream |
| `5173` | HTTP | Vite TypeScript dev server |
| `41234` | UDP | Native Android discovery & audio relay |

---

## 📊 Component Status Matrix

| Component | Status | Tech | Purpose |
|:---|:---|:---|:---|
| `hifi-server` | ✅ Running | Rust, Axum 0.8, `wtransport` | Signaling + WebTransport + UDP relay |
| `dsp-kernel` | ✅ Compiled | Rust + SIMD `f32x4` WASM | 64-tap Sinc ASRC, True-Peak Limiter |
| `wasm-broadcaster` | ✅ Compiled | Rust + `wasm-bindgen` | Zero-GC browser broadcast engine |
| `hifi-streamer-desktop` | ✅ Working | Tauri v2, `cpal`, WASAPI | Native system audio capture |
| `hifi-streamer-daemon` | ✅ Working | Rust, `cpal`, ASIO | Background headless audio daemon |
| `native-receiver` (Android) | ✅ APK builds | Kotlin Compose, Oboe, Rust JNI | Native AAudio Exclusive receiver |
| Web Broadcaster (`broadcaster.html`) | ✅ Working | TypeScript, AudioWorklet, E2EE | Web studio console |
| Web Receiver (`index.html`) | ✅ Working | TypeScript, WebRTC, WebTransport | Browser audio player |
| Test Suite (21 suites) | ✅ 100% Pass | Node.js | `npm test` |

---

## 👨‍💻 Developer Commands

```powershell
# Run all 21 automated test suites (DSP, ASRC, FEC, E2EE, Limiter)
npm test

# Build DSP Kernel WASM (scalar + simd + relaxed-simd bundles)
npm run build:wasm

# Build Rust WASM Broadcaster Engine
node scripts/build-wasm-broadcaster.js

# Build TypeScript + Vite frontend bundle (production)
npm run build:vite

# Start Vite dev server only (for UI development)
npx vite --host 127.0.0.1

# Run Rust server (debug mode, faster compile)
cargo run --manifest-path hifi-server\Cargo.toml

# Run Rust server (release mode, optimized)
cargo run --release --manifest-path hifi-server\Cargo.toml

# Check entire Rust workspace for errors
cargo check

# Run the headless native daemon (alternative to Desktop app)
cargo run --release --manifest-path hifi-streamer-daemon\Cargo.toml

# Build Android Rust JNI
powershell -ExecutionPolicy Bypass -File .\native-receiver\build_rust_android.ps1

# Build Android Rust JNI in release mode (for production APK)
powershell -ExecutionPolicy Bypass -File .\native-receiver\build_rust_android.ps1 -Release
```

---

## 🛡️ Security & Privacy

- **End-to-End Encryption:** Every audio session uses an ephemeral Curve25519 ECDH key exchange. Audio payloads are encrypted with ChaCha20-Poly1305 AEAD. The relay server only ever sees ciphertext — it cannot decrypt the audio.
- **Room PINs:** 6-digit collision-resistant PINs auto-expire after 10 minutes of inactivity.
- **Memory Safety:** 100% of network parsing, DSP processing, and buffer management runs in memory-safe Rust and WebAssembly. No `unsafe` code in the audio path.
- **No Cloud Dependency:** Operates entirely on your local network. No audio data leaves your LAN.

---

## 🔍 Troubleshooting

| Problem | Solution |
|:---|:---|
| **"Certificate not trusted" in browser** | Click Advanced → Proceed. Required for self-signed cert. |
| **SharedArrayBuffer unavailable** | Ensure you're on `https://` (not `http://`). Caddy must be running. |
| **WebTransport connection fails** | Port `4433` UDP must be open in your firewall. Check Windows Defender Firewall → Advanced → Inbound Rules. |
| **Android app can't discover broadcaster** | Ensure port `41234` UDP is open. Try entering the broadcaster IP manually instead of auto-discover. |
| **Audio stutters / drops** | Try switching from **INSTANT** to **STUDIO** preset. Check if Wi-Fi power saving is enabled on the receiver device (disable it). |
| **Rust server won't start** | Run `cargo check --manifest-path hifi-server\Cargo.toml` to check for errors. Ensure port `3001` is not already in use. |
| **Vite build fails** | Run `npm install` first. Check that Node.js ≥ 20 is installed (`node -v`). |
| **WASM build fails** | Ensure `wasm-bindgen-cli` is installed (`cargo install wasm-bindgen-cli`) and `wasm32-unknown-unknown` target is added (`rustup target add wasm32-unknown-unknown`). |
| **Android JNI build fails** | Verify NDK 28.x path in `build_rust_android.ps1`. Install `cargo-ndk` (`cargo install cargo-ndk`). |
