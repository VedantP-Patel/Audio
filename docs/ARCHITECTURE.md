# HiFi Audio Streamer — System Architecture & Graphs

This document maps every crate, module, protocol, adaptive state machine, and synchronization loop in **HiFi Audio Streamer (`v9.0.0`)**.

---

## 1. End-to-End Audio & Control Topology

```mermaid
flowchart LR
    subgraph PC["Windows Broadcaster PC"]
        WASAPI["WASAPI System Loopback<br/>(cpal 0.17 / flexaudio)"]
        AT["AutoTuneController<br/>(1-4: 24-bit PCM, 5+/RF: Opus)"]
        METERS["NativeMeterFrame Tap<br/>(25 Hz VU / dBFS / LUFS / FFT)"]
        UI["Tauri v2 Studio UI<br/>(broadcaster.html)"]
        SRV["hifi-server<br/>(Axum + Socket.IO + UDP Relay)"]
        CACHE["RelayPacketCache<br/>(1024-slot RTP seq16 ring)"]
        COOLDOWN["NackCooldownTracker<br/>(20 ms/peer storm guard)"]

        WASAPI --> AT
        WASAPI --> METERS --> UI
        AT -->|"127.0.0.1:41234 (or direct UDP)"| SRV
        SRV <--> CACHE
        SRV <--> COOLDOWN
    end

    subgraph NET["LAN / Wi-Fi Hotspot / USB Tethering"]
        UDP_A["UDP :41234<br/>Audio + NTP PING/PONG + Beacons"]
        UDP_R["UDP :41235<br/>RTCP NACK Retransmit"]
        TCP_H["TCP :3000<br/>HTTP/PWA + Socket.IO + /api/*"]
    end

    subgraph ANDROID["Android Native Receiver (Kotlin + Rust JNI)"]
        N_RX["UDP Recv Thread (SCHED_FIFO)<br/>+ Lock-free SPSC"]
        N_SYNC["ClockSync (64 s window)<br/>+ HAL outLat Calibration"]
        N_DSP["StreamingSinc 256-phase ASRC<br/>+ Burg AR PLC"]
        N_OUT["Oboe / AAudio<br/>(Exclusive ~4 ms / Shared ~28-45 ms)"]

        N_RX --> N_SYNC --> N_DSP --> N_OUT
    end

    subgraph WEB["Browser / iOS / Desktop PWA"]
        W_IO["Socket.IO / WebRTC / WebTransport"]
        W_EXT["AudioWorklet: pcm-extractor<br/>(wasm-pcm-extractor)"]
        W_DSP["AudioWorklet: pcm-player<br/>(dsp-kernel.wasm SIMD/Scalar)"]
        W_SPK["Web Audio Destination"]

        W_IO --> W_EXT --> W_DSP --> W_SPK
    end

    SRV <-->|UDP| UDP_A <--> N_RX
    SRV <-->|RTCP| UDP_R <--> N_RX
    SRV <-->|HTTP/WS| TCP_H <--> W_IO
    TCP_H -.->|QR / Discovery / /api/listeners| ANDROID
```

---

## 2. Workspace Crate & Frontend Dependency Graph

```mermaid
flowchart TD
    CORE["hifi-core<br/>(Wire Packet, ClockSync, StreamingSinc ASRC,<br/>Burg PLC, ChaCha20 E2EE, Codec, RT Priority)"]

    SRV["hifi-server<br/>(Axum HTTP :3000, Socket.IO,<br/>UDP :41234 Relay, RTCP :41235 NACK,<br/>mDNS, RelayPacketCache)"]
    DESK["hifi-streamer-desktop<br/>(Tauri 2.13 Desktop Broadcaster,<br/>WASAPI Loopback, AutoTuneController)"]
    AND_RUST["native-receiver/rust-core<br/>(Android JNI + Oboe AudioCallback + mDNS)"]
    PROBE["latency-probe<br/>(Acoustic Chirp + Callback Bench CLI)"]

    DSP_K["dsp-kernel<br/>(Browser WASM: Scalar, +simd128, +relaxed-simd)"]
    W_EXT["wasm-pcm-extractor<br/>(AudioWorklet WASM Demuxer)"]
    W_BRC["wasm-broadcaster<br/>(Browser Capture WASM)"]

    VITE["Vite 8 + TypeScript Frontend<br/>(broadcaster.html, receiver.html, AudioWorklets)"]
    APK["Android App<br/>(Kotlin + Jetpack Compose + Media3 + Oboe 1.11.2)"]

    CORE --> SRV
    CORE --> DESK
    CORE --> AND_RUST
    CORE --> PROBE
    CORE --> DSP_K
    DSP_K --> W_EXT
    CORE --> W_BRC

    W_EXT --> VITE
    DSP_K --> VITE
    W_BRC --> VITE
    VITE -->|"dist/ embedded in Tauri + served by hifi-server"| SRV
    VITE --> DESK
    AND_RUST -->|"libhifi_receive_core.so (JNI)"| APK
```

---

## 3. Adaptive Codec State Machine (`--format auto`)

`AutoTuneController` keeps small groups and solo listeners on uncompressed **24-bit studio PCM** and only engages **Fullband Opus** (`320 kbps` -> `256 kbps`) with larger packet frames when receiver count or sustained Wi-Fi RF load warrants airtime reduction.

```mermaid
stateDiagram-v2
    [*] --> PCM24_Solo_Small

    state PCM24_Solo_Small {
        [*] --> Compact24Bit: "1-4 clean receivers (24-bit PCM, 2304 kbps @ 48 kHz)"
        Compact24Bit --> Packed24Bit: "3-4 receivers (240-frame MTU pack)"
        Packed24Bit --> Compact24Bit: "1-2 receivers (low-delay <=128 frames)"
    }

    PCM24_Solo_Small --> Opus_320k_10ms: "active_count >= 5 OR<br/>worst_jitter_ms > 40 OR<br/>nack_rate > 2.5/s (sustained >= 3s)"
    Opus_320k_10ms --> Opus_256k_20ms: "active_count >= 9 OR<br/>severe RF congestion"

    Opus_256k_20ms --> Opus_320k_10ms: "RF clean >= 10s & count <= 7"
    Opus_320k_10ms --> PCM24_Solo_Small: "active_count <= 3 &<br/>worst_jitter_ms < 25 &<br/>nack_rate < 0.8/s (sustained >= 10s)"
```

---

## 4. Clock Sync, HAL Calibration & Packet Recovery Sequence

```mermaid
sequenceDiagram
    participant PC as Desktop / hifi-server (:41234 / :41235)
    participant A1 as Android Phone A (Shared HAL ~28 ms)
    participant A2 as Android Phone B (Shared HAL ~44 ms)

    Note over PC,A2: 1. Discovery & Fast Startup Clock Burst (every 40 ms x 6)
    PC-->>A1: HIFI_BROADCASTER UDP Beacon (or mDNS)
    A1->>PC: HIFI_PING + PIN (registers listener)
    A1->>PC: 0xFF NTP PING [net_jitter_ms, playout_budget_ms]
    PC-->>A1: 0xFF NTP PONG [t1, t2, t3, group_delay_ms]
    A2->>PC: 0xFF NTP PING [net_jitter_ms, playout_budget_ms]
    PC-->>A2: 0xFF NTP PONG [t1, t2, t3, group_delay_ms]

    Note over PC,A2: 2. Group Acoustic Alignment (1 Hz PONG updates)
    Note right of PC: Solo: group_delay_ms = 0<br/>Multi-device: max(outLat + netJitter) clamped 16..180 ms
    PC->>A1: Audio RTP Packet (seq16, sender_ts_us, 24-bit PCM / Opus)
    PC->>A2: Audio RTP Packet (seq16, sender_ts_us, 24-bit PCM / Opus)

    Note over A1,A2: 3. Sub-Sample Drift & Loss Concealment
    A1->>A1: One-shot initial phase snap -> StreamingSinc 256-phase ASRC
    A2--xPC: Missing seq16 -> RTCP NACK (:41235, 20 ms per-peer cooldown)
    PC-->>A2: Retransmit cached packet from RelayPacketCache (1024 slots)
    A2->>A2: If still missing -> Burg AR PLC + 2 ms cosine recovery crossfade
```

---

## 5. Wire Format & Network Ports

### Audio Packet Header (`32` Bytes Fixed)
| Offset | Size | Field | Notes |
|---|---|---|---|
| `0..4` | 4 B | Magic / Stream ID | Identifies HiFi audio stream |
| `4..12` | 8 B | `sender_ts_us` | Monotonic microsecond capture timestamp (`u64` LE) |
| `12..16` | 4 B | `seq` (`u32`) | Monotonic packet sequence (`seq16 = seq as u16` for RTCP NACKs) |
| `16..20` | 4 B | `sample_rate` | Capture sample rate (e.g. `48000`) |
| `20` | 1 B | `format_byte` | Low nibble = codec (`0=PCM16`, `1=Float32`, `2=Opus`, `3=FLAC`, `4=PCM24`); High nibble = flags (`has_ptp`, `encrypted`, etc.) |
| `21` | 1 B | `channels` | Channel count (`2` stereo) |
| `22..32` | 10 B | Header extension / E2EE nonce metadata | Reserved / E2EE ChaCha20-Poly1305 session tag |

### Network Ports
| Port | Protocol | Purpose |
|---|---|---|
| `3000` | TCP | Web UI (`broadcaster.html`, `receiver.html`), Socket.IO signaling, `/api/status`, `/api/listeners`, `/api/network-info` |
| `41234` | UDP | Audio frames, `HIFI_PING` registration, `0xFF` NTP `PING/PONG`, LAN `HIFI_BROADCASTER` beacons |
| `41235` | UDP | RTCP NACK packet loss retransmission requests |
