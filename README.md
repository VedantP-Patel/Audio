# HiFi Audio Streamer (`v9.0.0`)

**Bit-perfect, synchronized multi-device wireless audio streaming** from Windows to Android phones, tablets, and web browsers — built with Rust, WASAPI Direct Loopback, Oboe/AAudio, WebAssembly SIMD DSP, and Tauri.

> **Want to run it right now with ZERO coding tools?**
> Download the prebuilt **Windows Portable ZIP** and **Android APK** from [**GitHub Releases**](https://github.com/VedantP-Patel/Audio/releases/latest) — no Rust, Node.js, MSYS2, or Android Studio needed. See [**`docs/SETUP_GUIDE.md`**](docs/SETUP_GUIDE.md).

---

## High-Level Architecture

```mermaid
flowchart LR
    PC["Windows PC<br/>WASAPI Loopback + Tauri 2.13<br/>+ AutoTune (24-bit PCM / Opus)"]
    SRV["hifi-server<br/>UDP :41234 | RTCP :41235 | HTTP/WS :3000<br/>RelayPacketCache + NACK Guard"]
    AND["Android App (HiFi Receive)<br/>Kotlin + Rust JNI + Oboe 1.11.2<br/>ClockSync + StreamingSinc + Burg PLC"]
    WEB["Web PWA Receiver<br/>AudioWorklet + dsp-kernel.wasm (SIMD)"]

    PC --> SRV
    SRV <-->|UDP + RTCP NACK| AND
    SRV <-->|HTTP / WebSocket / WebRTC| WEB
```

For full pipeline, crate dependency, state-machine, and clock-sync sequence diagrams, read [**`docs/ARCHITECTURE.md`**](docs/ARCHITECTURE.md).

---

## Quick Start (End Users — No Dependencies)

1. **Windows PC**: Download `HiFi-Audio-Streamer-Windows-Portable.zip` from [**Releases**](https://github.com/VedantP-Patel/Audio/releases/latest), extract it, and double-click **`start.bat`**.
2. **Android**: Install `HiFi-Receive-Android-arm64-v8a.apk` (or `universal.apk`), connect to the same Wi-Fi/hotspot (or USB Tethering), allow **Local Network Access** on Android 17+, and connect automatically (or via QR / PIN).
3. **Any Browser (iOS / macOS / Linux)**: Open `http://<PC-LAN-IP>:3000/receiver.html`.

---

## Repository & Documentation Map

```text
Audio/
├── .github/workflows/
│   ├── ci.yml                     # Rust, WASM (scalar/simd/relaxed), Node, Android & Docker CI
│   └── release.yml                # Automated GitHub-built Windows Portable ZIP + Android APKs
├── docs/
│   ├── ARCHITECTURE.md            # Mermaid topology, crate graph, codec state machine & sync sequence
│   ├── SETUP_GUIDE.md             # Zero-dependency user setup, developer build guide & troubleshooting
│   └── reference/
│       ├── LATENCY_BASELINE.md    # Phase 0 latency instrumentation & benchmark methodology
│       └── phase0_architecture.md # Initial Phase 0 system analysis archive
├── hifi-audio-streamer/           # Main Cargo + Vite + Tauri + Android workspace
│   ├── hifi-core/                 # Shared wire format, ClockSync, StreamingSinc ASRC, Burg PLC, E2EE
│   ├── hifi-server/               # Async Axum/Socket.IO server + UDP relay + RelayPacketCache
│   ├── hifi-streamer-desktop/     # Tauri 2.13 Windows WASAPI loopback broadcaster
│   ├── dsp-kernel/                # Browser WASM DSP + SIMD/relaxed-SIMD kernels
│   ├── wasm-pcm-extractor/        # Browser AudioWorklet WASM packet demuxer
│   ├── wasm-broadcaster/          # Browser capture WASM module
│   ├── latency-probe/             # Acoustic chirp & DSP callback benchmark CLI
│   ├── native-receiver/           # Android Kotlin/Compose + Rust JNI/Oboe receiver
│   ├── src/ & tests/              # Vite 8 TypeScript frontend, AudioWorklets & automated checks
│   ├── start.bat / start.ps1      # One-click Windows launcher (portable & source checkouts)
│   └── README.md                  # Workspace build & launcher reference
└── README.md                      # You are here
```

---

## Documentation Index
- [**Setup & Troubleshooting Guide**](docs/SETUP_GUIDE.md) — End-user quick start (no dependencies), launcher flags, source builds, and common fixes.
- [**System Architecture & Graphs**](docs/ARCHITECTURE.md) — Mermaid diagrams, adaptive codec transitions, wire header format, and network ports.
- [**Workspace Quick Reference**](hifi-audio-streamer/README.md) — Cargo, npm, WASM, Android, and Docker build commands.
- [**Latency Baseline Archive**](docs/reference/LATENCY_BASELINE.md) — `latency-probe` rig and instrumentation methodology.
