# Product Requirements Document (PRD)
## HiFi Audiophile & Esports Real-Time Audio Streamer

**Document Version:** 9.0.0  
**Status:** Approved & Production Ready (v9.0.0 Studio & Native Edition)  
**Date:** Q3 2026 – Q2 2027  
**Target Platforms:** Native Desktop (macOS / Windows / Linux), Native Mobile (Android / iOS), Web (Chrome, Edge, Firefox, Safari)

---

## 1. Executive Summary & Vision

The **HiFi Audiophile & Esports Audio Streamer** is an ultra-low latency, reference-grade digital audio transmission system built on modern native systems and modern Web Standards (Web Audio API, AudioWorklet, WebAssembly SIMD, HTTP/3 WebTransport QUIC, and WebRTC DataChannels).

It allows users to capture any system audio (from browser tabs, full desktop screens, or professional studio audio interfaces via WASAPI/ASIO) and stream it wirelessly or over LAN to any secondary device—such as smartphones, tablets, home theater receivers, or competitive gaming headsets—with **OS-mixer-mediated near-bit-perfect audio fidelity (>180 dB SNR worklet boundary with Wasm SIMD Sinc)** and **near-zero physical latency (< 1.5 ms to 5.0 ms on wired LAN / WMM QoS)**.

### Key Value Propositions
1. **The Rank 1 Native Engine:** Direct WASAPI / CoreAudio / AAudio hardware bypass via native Rust cores (`hifi-streamer-desktop` & `hifi_receive_core`), delivering absolute sub-millisecond (**< 0.5 ms – 1.5 ms**) glass-to-glass latency, completely circumventing OS software mixers.
2. **Rust WebAssembly Broadcaster Engine (`wasm-broadcaster`):** Complete elimination of JavaScript garbage collection micro-stutters in the browser. Rust handles signaling and WebRTC state machines natively while preserving 100% pixel-to-pixel glassmorphism UI fidelity.
3. **HTTP/3 WebTransport (QUIC Datagrams):** Native UDP datagram transport running on port 4433 via Rust `wtransport`, giving modern browsers raw UDP speed with zero TCP head-of-line blocking.
4. **64-Bit Double Precision DSP & 32-Bit Float DXD:** Internal processing calculated at 64-bit precision for infinite dynamic range and zero quantization noise. Network transmission supports uncompressed 192kHz/384kHz 32-Bit Float PCM (DXD studio mastering quality).
5. **True-Peak (ISP) Protection & Soft Knee Limiting:** 4x oversampling inter-sample peak detector reporting live `dBTP` with lookahead gain reduction, preventing digital clipping across all DAC outputs.
6. **The 4-Tier Graceful Degradation Staircase:**
   - **Tier 1 (Native UDP / AAudio):** Native Android/Desktop apps communicating over raw UDP sockets with Oboe AAudio Exclusive Mode.
   - **Tier 2 (HTTP/3 WebTransport QUIC):** Chrome/Edge/Android browsers streaming raw uncompressed datagrams over QUIC.
   - **Tier 3 (WebRTC DataChannel):** Universal browser peer-to-peer UDP channels with XOR Parity FEC.
   - **Tier 4 (Binary WebSocket / Engine.io):** Raw TCP frame streaming (`__BCAST_CHUNK__`) with Nagle's algorithm disabled (`TCP_NODELAY`) when UDP is strictly blocked.

---

## 2. Target Audience & Use Cases

| User Persona | Primary Needs & Pain Points | Solution Offered |
| :--- | :--- | :--- |
| **Audiophiles & HiFi Enthusiasts** | Requires bit-perfect transmission without OS mixer coloration, resampling artifacts, or lossy compression (Bluetooth SBC/AAC). | **32-Bit Float Native / 64-Bit Float / 24-Bit Studio PCM** modes; **64-Tap Polyphase Sinc Resampler**; **Studio Master DSP Suite** with **FLAT (Bit-Perfect Direct Bypass)**. |
| **Esports Gamers & Competitive Players** | Cannot tolerate traditional wireless or Bluetooth audio delay (40 ms – 200 ms). Needs sub-5 ms real-time audio for directional footstep accuracy. | **INSTANT Mode (1ms–2ms)** and **ESPORTS Mode (3.5ms)**; **0.5ms–1.0ms packetization**; direct WebTransport / WebRTC binary streaming. |
| **Studio Engineers & Producers** | Needs a reliable way to stream live DAW monitor mixes over local network to client phones or secondary reference monitors. | QR Code room sharing; custom gain trim (-60dB to +6dB); 4-Band Mastering EQ and Headphone Spatial Crossfeed. |
| **Mobile Everyday Listeners** | Uses smartphone as a wireless receiver around the house; needs long battery life without phone getting hot. | **Android Native Oboe AAudio app** with exclusive DAC mode; **6.6 FPS mobile visualizer throttling**; Page Visibility API auto-suspension. |

---

## 3. Core System Architecture

```
┌─────────────────────────────────────────────────────────────────────────────┐
│                    BROADCASTER (System / Audio Interface)                   │
├─────────────────────────────────────────────────────────────────────────────┤
│  Native Desktop (WASAPI Loopback via cpal) OR Web AudioWorklet Capture      │
│  └── Rust WASM Broadcaster Engine (wasm-broadcaster)                        │
│       ├── Bit-Perfect Float32 / Float64 Pass-Through                        │
│       ├── TPDF Dither + 2nd-Order Psychoacoustic Noise Shaping              │
│       ├── Dynamic Batching (0.5ms / 1.0ms / 1.25ms Packets)                 │
│       └── Curve25519 ECDH + ChaCha20-Poly1305 E2EE Encryption               │
└─────────────────────────────────────┬───────────────────────────────────────┘
                                      │
         ┌────────────────────────────┴────────────────────────────┐
         │ HTTP/3 QUIC (4433) / WebRTC DataChannel / Native UDP    │
         ▼                                                         ▼
┌───────────────────────────────────────┐ ┌───────────────────────────────────┐
│     RECEIVER (Web / Safari / Chrome)  │ │   ANDROID NATIVE (AAudio DAC)     │
├───────────────────────────────────────┤ ├───────────────────────────────────┤
│ • HighFidelityPCMPlayer AudioWorklet  │ │ • Oboe AudioStreamBuilder         │
│ • 65,536-Sample Circular Ring Buffer  │ │ • PerformanceMode::LowLatency     │
│ • Proportional-Integral (PI) PLL Clock│ │ • SharingMode::Exclusive          │
│ • 64-Tap SIMD Polyphase Sinc ASRC     │ │ • Rust JNI (hifi_receive_core)    │
│ • 4x True-Peak ISP Limiter            │ │ • Lock-Free ArrayQueue & Sinc ASRC│
│ • Studio Master DSP (EQ/Crossfeed)    │ │ • XOR Parity FEC Recovery         │
└───────────────────────────────────────┘ └───────────────────────────────────┘
```

---

## 4. Latency Profiles & Technical Specifications

| Profile Name | Target Headroom | Max Ceiling | Packet Size (`BATCH_SIZE`) | Total End-to-End Latency (LAN) | Recommended Use Case |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **INSTANT (`1ms–2ms`)** | `1.5 ms` (72 samples) | `7.0 ms` (336 samples) | `0.50 ms` (24 samples) | **~1.2 ms – 2.0 ms** | Wired Ethernet / Wi-Fi 6 + WMM; competitive esports gaming where instant pass-through is critical. |
| **ESPORTS (`3.5ms`)** | `3.5 ms` (168 samples) | `14.0 ms` (672 samples) | `1.00 ms` (48 samples) | **~3.5 ms – 4.5 ms** | High-speed 5GHz Wi-Fi 6 + WMM; fast-paced competitive FPS/MOBA gaming. |
| **NATIVE / STUDIO (`5ms`)** | `5.0 ms` (240 samples) | `15.0 ms` (720 samples) | `1.25 ms` (60 samples) | **~5.0 ms – 6.0 ms** | **Default Recommendation.** Studio monitoring, critical music listening, and high-fidelity lossless streaming. |
| **DOUBLE BUFFER (`10ms`)** | `10.0 ms` (480 samples) | `25.0 ms` (1,200 samples) | `1.25 ms` (60 samples) | **~10.0 ms – 12.0 ms** | Congested home Wi-Fi networks or background multitasking. |
| **BLUETOOTH (`200ms`)** | `200.0 ms` (9,600 samples) | `500.0 ms` (24,000 samples) | `1.25 ms` (60 samples) | **~200 ms + BT Jitter** | Bluetooth wireless headphones or soundbars (compensates for hardware BT codec buffers). |

---

## 5. Security & Privacy Guarantees

1. **Per-Room E2EE (ChaCha20-Poly1305):** During the signaling handshake, peers exchange public keys over X25519 ECDH. The audio frames are encrypted at origin. The Rust relay server routes only ciphertext.
2. **Room PIN Isolation:** Broadcasters generate 6-digit numeric room PINs. PINs auto-expire after `ROOM_TTL` (10 minutes) if unassigned.
3. **No Third-Party Cloud Dependency:** Operates 100% locally on your LAN. No telemetry is sent to external servers.
