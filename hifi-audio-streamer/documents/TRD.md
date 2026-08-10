# Technical Requirements Document (TRD)
## HiFi Audiophile & Esports Real-Time Audio Streamer

**Document Version:** 9.0.0  
**System Architecture:** Hybrid Native + Web Architecture. Zero-Latency Rust Server (`hifi-server`) with HTTP/3 QUIC (`wtransport`) & Axum WebSockets, Rust WASM Broadcaster (`wasm-broadcaster`), SIMD DSP Kernel (`dsp-kernel`), Native Android Receiver (`hifi_receive_core`), and Tauri v2 Desktop Broadcaster (`hifi-streamer-desktop`).  
**Date:** Q3 2026 – Q2 2027  

---

## 1. System Overview & Technical Scope

The **HiFi Audiophile & Esports Audio Streamer** captures multichannel studio audio on a broadcaster host, packetizes and quantizes the stream with optional dithering and psychoacoustic noise shaping, transmits it over multi-tier UDP/QUIC channels with **Adaptive XOR Parity FEC**, and reconstructs the waveform on receivers using Quartz Phase-Locked PI clock synchronization and 64-tap Polyphase Sinc Asynchronous Sample Rate Conversion.

### Multi-Tier Audio Transport Protocol Ladder
1. **Tier 1 (Native UDP / AAudio):** Direct UDP datagram transmission from broadcaster to Android/Desktop receivers, ingested by `hifi_receive_core` and fed into Oboe AAudio in Exclusive Mode (< 1.5ms latency).
2. **Tier 2 (HTTP/3 WebTransport QUIC):** Browser-to-server and server-to-browser UDP datagrams over QUIC on UDP port `4433` via `wtransport`. Bypasses TCP head-of-line blocking for Chrome and Android Web clients.
3. **Tier 3 (WebRTC DataChannel):** Universal browser peer-to-peer binary UDP channel with adaptive bitrates, DSCP Voice QoS tagging, and XOR FEC packet recovery.
4. **Tier 4 (Engine.io Raw Binary WebSocket Relay):** When UDP is blocked by firewalls, falls back to raw Engine.io frames (`Message::Text("__BCAST_CHUNK__")` + `Message::Binary`) over TCP with `TCP_NODELAY = true`.

---

## 2. Component Specifications

### 2.1 WebAssembly SIMD DSP Kernel (`dsp-kernel`)
- **Language:** Rust (edition 2024), compiled to `wasm32-unknown-unknown` via `wasm-bindgen`.
- **SIMD Acceleration:** Genuine `f32x4` SIMD vectorization (`+simd128`) on contiguous sample arrays, processing 4 audio samples per instruction.
- **Triple-Bundle Output:**
  - `dsp-kernel.relaxed.wasm`: Compiled with `+simd128,+relaxed-simd` (FMA instruction fusion).
  - `dsp-kernel.simd.wasm`: Compiled with standard `+simd128`.
  - `dsp-kernel.wasm`: Pure scalar baseline fallback for older browsers.
- **Algorithms:**
  - 64-Tap Polyphase Windowed Sinc Resampler (>180 dB SNR).
  - 6-Point 5th-Order Lagrange Polynomial Interpolator (>160 dB SNR).
  - 4x True-Peak Inter-Sample Peak (ISP) detector with lookahead rational asymptotic limiter.
  - Curve25519 ECDH Keypair derivation & ChaCha20-Poly1305 AEAD cipher.

### 2.2 Rust WebAssembly Broadcaster Engine (`wasm-broadcaster`)
- **Language:** Rust with `wasm-bindgen` and `web-sys`.
- **Purpose:** Replaces heavy JavaScript loops with a compiled native state machine, eliminating browser garbage collection stalls.
- **Modules:**
  - `engine.rs`: Coordinates `BroadcasterEngine`, session lifecycles, and ring buffer draining.
  - `webrtc.rs`: Wraps `RtcPeerConnection` and `RtcDataChannel` with zero-allocation packet broadcast.
  - `signaling.rs`: Implements Socket.IO protocol framing (`40` upgrade and `42["host-room"]`) natively.

### 2.3 Rust Signaling & WebTransport Server (`hifi-server`)
- **HTTP & WebSockets:** Axum 0.8 on port `3000` with Tokio async runtime.
- **HTTP/3 WebTransport:** `wtransport` 0.7.1 listening on UDP port `4433`.
- **Zero-Copy Routing:** `WT_RECEIVERS` map routes incoming datagrams between broadcasters and receivers with zero intermediate heap allocation.
- **Socket Tuning:** `socket2` sets `SO_RCVBUF` / `SO_SNDBUF` to 1MB, `IP_TOS` to `0xB8` (DSCP Voice Priority), and `TCP_NODELAY = true`.

### 2.4 Android Native Receiver (`native-receiver`)
- **UI:** Kotlin + Jetpack Compose (Material 3) with real-time FFT spectrum, dual VU meters, 10-band EQ, and diagnostics.
- **Native Audio Core (`rust-core` / `hifi_receive_core`):**
  - Oboe C++ / Rust bindings targeting AAudio Exclusive Mode.
  - SPSC lock-free audio ring buffer.
  - Hardware clock-tracking ASRC PLL resampler.
  - XOR Parity Forward Error Correction (reconstructs dropped Wi-Fi packets instantly).

### 2.5 Desktop Broadcaster (`hifi-streamer-desktop`)
- **Framework:** Tauri v2 with Rust backend.
- **Capture:** `cpal` WASAPI Loopback on Windows with time-critical thread priority, capturing uncompressed 32-bit float master audio directly from the sound card.

---

## 3. Binary Packet Wire Format

Each audio packet consists of an 8-byte header followed by interleaved PCM or 32-bit float samples:

```
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|  Format Tag   |       Sample Rate Code (24-bit unsigned)      |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|          Monotonic Sequence Number (32-bit unsigned)          |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                                                               |
+               Interleaved Audio Samples Payload               +
|                  (L0, R0, L1, R1, L2, R2, ...)                |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
```

| Format Tag | Encoding | Bytes/Sample | Processing |
| :---: | :--- | :---: | :--- |
| `0` | `int16` | 2 | DC blocking (`R=0.99975`), TPDF Dither, 2nd-order error feedback |
| `1` | `float32` | 4 | **Bit-Perfect Native Pass-Through** (Zero dither/filter) |
| `3` | `float64` | 8 | **Bit-Perfect Studio Master Pass-Through** |
| `4` | `int24` | 3 | DC blocking, TPDF Dither, 2nd-order psychoacoustic noise shaping |
| `5` | `hybrid` | 3 | Split-Layer Opus base + PCM residual difference |

---

## 4. Build & Verification Commands

```powershell
# 1. Compile Wasm DSP Kernel (triple bundle: relaxed / simd / scalar)
node scripts/build-wasm.js

# 2. Compile Rust WASM Broadcaster
node scripts/build-wasm-broadcaster.js

# 3. Build & Test Rust Backend Server
cargo test --manifest-path hifi-server/Cargo.toml
cargo build --release --manifest-path hifi-server/Cargo.toml

# 4. Run Full 21-Suite Verification
npm test
```
