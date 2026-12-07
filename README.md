# HiFi Audio Streamer (`v9.0.0`)

**Bit-perfect, synchronized multi-device wireless audio streaming** from Windows to Android phones, tablets, and web browsers — built with Rust, WASAPI Direct Loopback, Oboe/AAudio, WebAssembly SIMD DSP, and Tauri.

> **Don't want to install Rust, Node.js, MSYS2, or Android Studio?**
> Head straight to [**GitHub Releases**](https://github.com/VedantP-Patel/Audio/releases) to download the ready-to-run **Windows Portable ZIP** and **Android APK**.

---

## 1. Easy Setup (No Dev Tools / Dependencies Required)

### Step 1 — Windows PC (Broadcaster)
1. Download **`HiFi-Audio-Streamer-Windows-Portable.zip`** from the [**latest Release**](https://github.com/VedantP-Patel/Audio/releases/latest).
2. Extract the ZIP to any folder (e.g. `C:\HiFiAudio\`).
3. Double-click **`start.bat`**.
   - First launch may show a **Windows Firewall** prompt — allow **Private networks** so phones on your Wi-Fi or hotspot can reach TCP `:3000` and UDP `:41234`–`:41235`.
   - The Desktop Broadcaster starts capturing system audio automatically via **Hardware WASAPI Direct Mode** with a live Room PIN (default `52460288` or custom 8 digits).

> **Requirement:** Windows 10/11 (WebView2 runtime, preinstalled on modern Windows). No Rust, Node.js, or SDK needed.

### Step 2 — Android Devices (Native Receiver App)
1. On your Android phone/tablet, download **`HiFi-Receive-Android-arm64-v8a.apk`** (recommended for modern phones) or **`HiFi-Receive-Android-universal.apk`** (works on all ABIs) from [**Releases**](https://github.com/VedantP-Patel/Audio/releases/latest).
2. Tap the `.apk` file to install it (enable *"Install unknown apps"* for your browser/file manager if prompted).
3. Connect the phone to the **same Wi-Fi network or hotspot** as your PC (or enable **USB Tethering** for ultra-low latency).
4. Open **HiFi Receive**:
   - **Android 17+ (`API 37`)**: Tap **Allow** if prompted for **Local Network Access** (`ACCESS_LOCAL_NETWORK`), otherwise Android blocks LAN discovery & UDP audio.
   - The app automatically discovers the broadcaster over mDNS/UDP (`HIFI_BROADCASTER`) or lets you scan the QR code / enter the PC's LAN IP + 8-digit Room PIN.

### Step 3 — iOS / macOS / Linux / Extra Browsers (Zero-Install Web PWA)
Any device with a modern browser can listen without installing an app:
- Open `http://<YOUR-PC-LAN-IP>:3000/receiver.html` (or scan the QR code shown in the Desktop Broadcaster's **Network Hub**).
- *(Uncheck **Hardware WASAPI Direct Mode** in the broadcaster sidebar if streaming to browser receivers via WebRTC/WebSocket.)*

---

## 2. Key Features & Audio Architecture

| Component | Technology | Purpose |
|---|---|---|
| **Capture Engine** | Rust + Windows WASAPI Loopback (`cpal`) | Zero-copy system audio capture with `48 kHz` bypass & `~25 Hz` live meter telemetry (`L/R VU`, `dBFS`, `LUFS`, spectrum) |
| **Adaptive Transport (`auto`)** | `AutoTuneController` + `hifi-core` | Holds uncompressed **24-bit PCM** (`2304 kbps` @ 48 kHz) for solo & clean small groups (`1–4` receivers), and scales dynamically to **Fullband Opus** (`256–320 kbps`) with MTU packet packing (`5–20 ms`) for larger wireless groups (`5+`) or heavy RF jitter |
| **Multi-Device Sync** | `ClockSync` (64 s window) + `StreamingSinc` ASRC | Sub-2 s initial phase lock, `256`-phase linearly interpolated Blackman-Harris polyphase resampling (`f64` accumulators), and slew-limited drift tracking |
| **HAL Latency Calibration** | Android Oboe / AAudio + `PING/PONG` | Probes `calculate_latency_millis()` per device (`~4 ms` Exclusive vs `~28–45 ms` Shared HAL) and aligns every receiver to a shared acoustic `group_delay_ms` (`0 ms` when solo) |
| **Packet Loss & NACK Guard** | Burg AR PLC + `RelayPacketCache` (1024 slots) | Clickless raised-cosine PLC exit recovery, RTCP NACK retransmission on UDP `:41235`, and per-peer `20 ms` NACK storm cooldown |
| **Optional Encryption** | ChaCha20-Poly1305 E2EE | End-to-end authenticated packet encryption via shared room key |

### Network Ports

| Port | Protocol | Direction | Purpose |
|---|---|---|---|
| `3000` | TCP | Inbound to PC | Web UI (`broadcaster.html`, `receiver.html`), Socket.IO signaling, `/api/status`, `/api/listeners`, `/api/network-info` |
| `41234` | UDP | Bidirectional | Real-time audio stream (`PCM16`/`PCM24`/`Float32`/`Opus`), NTP clock sync (`PING`/`PONG`), LAN discovery beacons |
| `41235` | UDP | Bidirectional | RTCP NACK retransmission requests & packet recovery |

---

## 3. Repository Layout

```text
Audio-main/
├── .github/workflows/
│   ├── ci.yml                 # Host Rust, WASM (scalar/simd/relaxed), Node, Android & Docker CI
│   └── release.yml            # Builds Windows Portable ZIP + Android APKs on tags / dispatch
└── hifi-audio-streamer/
    ├── hifi-core/             # Shared Rust wire format, ClockSync, StreamingSinc ASRC, Burg PLC, E2EE
    ├── hifi-server/           # Async Axum/Socket.IO HTTP server + UDP relay + RelayPacketCache
    ├── hifi-streamer-desktop/ # Tauri Windows WASAPI loopback broadcaster + AutoTuneController
    ├── dsp-kernel/            # Browser WebAssembly DSP + SIMD/relaxed-SIMD kernels
    ├── wasm-pcm-extractor/    # Browser AudioWorklet WASM packet extractor
    ├── wasm-broadcaster/      # Browser capture WASM module
    ├── latency-probe/         # Acoustic round-trip & callback benchmark tool
    ├── native-receiver/       # Android Kotlin + Jetpack Compose + Rust JNI/Oboe receiver app
    ├── src/                   # Vite/TypeScript frontend & AudioWorklets
    ├── tests/                 # Node unit, golden vector, format contract & static lint checks
    ├── start.bat / start.ps1  # One-click Windows launcher (supports both portable & source trees)
    └── README.md              # Detailed project & developer documentation
```

---

## 4. Building from Source (Developers)

Full build instructions for Windows, Linux/Docker, WASM, and Android (including ADB multi-phone launch options) are documented in [**`hifi-audio-streamer/README.md`**](hifi-audio-streamer/README.md).
