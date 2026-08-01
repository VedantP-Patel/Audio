# Application Workflow & Sequence Diagrams ([APP_FLOW.md](file:///d:/Audio/hifi-audio-streamer/documents/APP_FLOW.md))
## HiFi Audiophile & Esports Real-Time Audio Streamer

This document outlines the complete system lifecycle, signaling handshake, connection state machine, and end-to-end audio packet flow across the Broadcaster, Signaling Server, and Receiver nodes.

### Contents
1. [End-to-End Audio Pipeline Architecture](#1-end-to-end-audio-pipeline-architecture)
2. [Signaling Handshake & Room Discovery Flow](#2-signaling-handshake--room-discovery-flow)
3. [Connection State & Buffer Adaptation State Machine](#3-connection-state--buffer-adaptation-state-machine)
4. [Mobile Ergonomics & Page Visibility Flow](#4-mobile-ergonomics--page-visibility-flow)
5. [Key Parameters & Glossary](#5-key-parameters--glossary)
6. [Error Handling & Edge Cases](#6-error-handling--edge-cases)
7. [Security Notes](#7-security-notes)
8. [v4.0.0 Studio & Enterprise Pipeline Flows](#8-v400-studio--enterprise-pipeline-flows)
9. [v5.0.0 All-In-One Wasm & Rust High-Performance Flows](#9-v500-all-in-one-wasm--rust-high-performance-flows)
10. [v6.0.0 Architecture Upgrades Flow](#10-v600-architecture-upgrades-flow)
11. [v7.0.0 E2EE & Tauri v2 Flow](#11-v700-e2ee--tauri-v2-flow)
12. [v8.0.0 The Rank 1 Native Engine Flow](#12-v800-the-rank-1-native-engine-flow)

---

## 1. End-to-End Audio Pipeline Architecture

```mermaid
graph TD
    subgraph BroadcasterHost["Broadcaster Host (PC / Studio Mac)"]
        A[System Audio / DAW / Microphone] -->|getDisplayMedia / getUserMedia| B(AudioContext: 48kHz-192kHz)
        B --> C[HighFidelityPCMExtractor AudioWorklet]
        C -->|Bit-Perfect Float32/Float64| D[Dynamic Packetizer]
        C -->|TPDF Dither + 2nd-Order Noise Shaping| D
        D -->|BATCH_SIZE: 0.5ms / 1ms / 1.25ms| E[8-Byte Binary Header Attachment]
    end

    subgraph NetworkLayer["Network Layer (WebRTC / LAN / Wi-Fi 6)"]
        E -->|WebRTC DataChannel Binary ArrayBuffer| F{Direct P2P UDP Stream}
        F -->|If WebRTC ICE Blocked by NAT| G[Socket.IO TCP Volatile Relay]
    end

    subgraph ReceiverHost["Receiver Host (Mobile Phone / Headphone / DAC)"]
        F --> H[processAudioPacket / Ring Buffer Write]
        G --> H
        H -->|Left & Right 65,536-Sample Rings| I[HighFidelityPCMPlayer AudioWorklet]
        I -->|PI Clock Drift Recovery + Quartz Lock| J[Wasm SIMD: Polyphase Sinc or 6-Point Lagrange]
        J --> K[4x True-Peak ISP Detector & Lookahead Limiter]
        K --> L[Studio Master DSP Suite: EQ / Crossfeed / Subsonic]
        L --> M[AudioContext.destination / Hardware DAC]
    end

    H -.->|Sequence Number Gap / Burst Loss| N[XOR Parity Adaptive FEC Reconstruction & Concealment]
    N -.-> I
```

---

## 2. Signaling Handshake & Room Discovery Flow

The application enables instant pairing without passwords via 6-Digit PINs and QR Codes. Below is the sequence diagram illustrating how a Broadcaster and Receiver discover each other, negotiate a WebRTC connection with WebSocket relay fallback, and how the two sides clean up on disconnect.

```mermaid
sequenceDiagram
    autonumber
    actor User as Broadcaster User
    participant B as Broadcaster UI (broadcaster.html)
    participant S as Rust Signaling Server (hifi-server)
    participant R as Receiver UI (receiver.html)
    actor Listener as Mobile Receiver User

    User->>B: Select Source & Click "Start Broadcast"
    B->>S: Socket.IO emit('join-broadcaster')
    S-->>B: emit('broadcaster-registered', { id: socket.id, pin })
    B->>B: Render 6-Digit PIN & QR Code URL (`/api/qr?url=...`)
    Note over S: PIN mapped to socket.id in-memory,<br/>expires after ROOM_TTL if unclaimed

    Listener->>R: Open receiver.html (Scan QR Code or Enter PIN)
    R->>S: Socket.IO emit('join-receiver', { pin })
    alt PIN Valid & Broadcaster Online
        S-->>R: emit('receiver-registered', { id: socket.id, connType })
        S->>B: emit('viewer-joined', { viewerId, viewerIp, connType })
    else PIN Invalid / Expired / Broadcaster Offline
        S-->>R: emit('join-error', { reason })
        R->>R: Show retry / re-scan prompt
    end

    Note over B,R: Broadcaster Initiates WebRTC Offer-Answer Handshake
    B->>B: Create RTCPeerConnection & DataChannel ('audio-stream')
    B->>S: emit('broadcaster-offer', { target: viewerId, offer })
    S->>R: emit('broadcaster-offer', { sender: broadcasterId, offer })
    R->>R: Create RTCPeerConnection & Set Remote Description
    R->>S: emit('viewer-answer', { target: broadcasterId, answer })
    S->>B: emit('viewer-answer', { sender: viewerId, answer })

    par ICE Candidate Exchange
        B->>S: emit('ice-candidate', { target, candidate })
        S->>R: emit('ice-candidate', { sender, candidate })
        R->>S: emit('ice-candidate', { target, candidate })
        S->>B: emit('ice-candidate', { sender, candidate })
    end

    alt WebRTC DataChannel Open (Success)
        B->>R: DataChannel.send(binaryAudioPacket) [Sub-millisecond P2P UDP]
        R->>R: Decode Header & Push to AudioWorklet Ring Buffer
    else WebRTC Blocked / ICE Failed (Fallback)
        B->>S: Socket.IO emit('audio-stream-chunk-targeted', { target, chunk })
        S->>R: Raw Engine.io `Message::Text("__BCAST_CHUNK__")` + `Message::Binary` [TCP Relay]
    end

    rect rgb(245, 245, 245)
    Note over B,R: Teardown / Failure Paths
    alt Listener Leaves or Closes Tab
        R->>S: Socket.IO disconnect
        S->>B: emit('viewer-left', { viewerId })
        B->>B: Close RTCPeerConnection for viewerId
    else Broadcaster Ends Stream or Disconnects
        B->>S: Socket.IO disconnect
        S->>R: emit('broadcaster-disconnected')
        R->>R: Close RTCPeerConnection, return to Disconnected state
    else ICE Connection Drops Mid-Stream
        R->>R: oniceconnectionstatechange -> 'disconnected'/'failed'
        R->>S: emit('request-ice-restart', { target: broadcasterId })
        S->>B: emit('request-ice-restart', { sender: viewerId })
        B->>B: Create new offer with iceRestart: true
    end
    end
```

---

## 3. Connection State & Buffer Adaptation State Machine

```mermaid
stateDiagram-v2
    [*] --> Disconnected: Page Load
    Disconnected --> Connecting: Click "Connect / Sync" or QR Scan
    Connecting --> WebRTCPeerActive: DataChannel 'onopen' Triggered
    Connecting --> WebSocketFallback: WebRTC Timeout / ICE Failed
    Connecting --> ConnectionError: PIN Invalid / Broadcaster Offline

    state WebRTCPeerActive {
        [*] --> QuartzPhaseLock: Clock Drift < ±0.75ms
        QuartzPhaseLock --> LagrangeInterpolating: Oscillator Drift > ±0.75ms
        LagrangeInterpolating --> QuartzPhaseLock: PI Loop Stabilized (readStep == 1.0)
    }

    state WebSocketFallback {
        [*] --> TCPVolatileBuffering: Degraded Fallback Mode (Supersedes Profile Ceilings to 10ms-50ms)
    }

    WebRTCPeerActive --> UnderrunRecovering: Buffer Starvation (Ring Empty)
    WebSocketFallback --> UnderrunRecovering: Network Spike / Packet Drop
    UnderrunRecovering --> WebRTCPeerActive: Buffer Refilled to TARGET_HEADROOM
    UnderrunRecovering --> WebSocketFallback: Buffer Refilled to TARGET_HEADROOM
    UnderrunRecovering --> Reconnecting: No Packets for RECONNECT_TIMEOUT

    Reconnecting --> Connecting: ICE Restart / Re-join Attempt
    Reconnecting --> Disconnected: Max Retries Exceeded

    WebRTCPeerActive --> Disconnected: Broadcaster Disconnects (`broadcaster-disconnected`)
    WebSocketFallback --> Disconnected: Broadcaster Disconnects
    ConnectionError --> Disconnected: User Dismisses Error / Retries
```

---

## 4. Mobile Ergonomics & Page Visibility Flow

To prevent thermal throttling on iOS Safari and Android Chrome during continuous listening, the receiver implements an event-driven background management flow, and uses the Media Session API and a Wake Lock so playback survives screen-off states:

```mermaid
graph LR
    A[Tab Active / Screen On] -->|visibilitychange: hidden| B[Pause Visualizer Animation Loop]
    B --> C[Stop Canvas Context Drawing & FFT Polling]
    C --> D[AudioWorklet Continues Bit-Perfect Audio Processing in Background]
    D -->|MediaSession API| F[Lock-Screen Playback Controls: Play/Pause/Stop]
    D -->|Screen Wake Lock Released| G[OS May Throttle JS Timers, Not Audio Thread]
    D -->|visibilitychange: visible| E[Resume Throttled 6.6 FPS Visualizer]
    E --> A
```

---

## 5. Key Parameters & Glossary

| Parameter / Term | Meaning | Typical Value |
|---|---|---|
| `BATCH_SIZE` | Duration of PCM audio bundled into a single network packet before sending | 0.5ms / 1ms / 1.25ms |
| `TARGET_HEADROOM` | Ring-buffer fill level the receiver tries to maintain to absorb jitter | `1.5ms–5.0ms` across active profiles (`INSTANT/ESPORTS/STUDIO` via WebRTC); when in **Degraded TCP/WebSocket Fallback Mode**, temporarily supersedes active profile ceilings to `10ms–50ms` |
| `MAX_HEADROOM` | Maximum ceiling allowed before fast-forward/resync kicks in | `7.0ms–15.0ms` across active WebRTC profiles; temporarily expanded when entering **Degraded TCP/WebSocket Fallback Mode** |
| `RECONNECT_TIMEOUT` | Time with no incoming packets before the receiver treats the link as dead and attempts recovery | Suggested 3–5s |
| `ROOM_TTL` | How long an unclaimed PIN/room stays valid on the signaling server | Suggested 10 min |
| Ring Buffer | Fixed-size circular buffer (65,536 samples per channel) written by the network layer and read by the AudioWorklet player | — |
| PI Clock Drift Recovery | Proportional-integral control loop that nudges playback read-speed to match the broadcaster's sample clock | — |
| Lagrange Interpolation | 6-point, 5th-order interpolation used to resample between ring-buffer samples when the read pointer is fractional | — |

---

## 6. Error Handling & Edge Cases

- **Invalid or expired PIN**: signaling server responds with `join-error`; receiver UI prompts to re-scan or re-enter rather than hanging silently.
- **Broadcaster goes offline mid-session**: server emits `broadcaster-disconnected`; receiver tears down its `RTCPeerConnection` and returns to `Disconnected` rather than looping on a dead buffer.
- **ICE failure mid-stream**: receiver requests an ICE restart via the signaling server instead of forcing a full re-pair (new PIN scan).
- **Sustained packet loss**: ring buffer applies last-sample-hold-and-fade concealment rather than passing silence or glitching, until enough new data arrives to resume normal interpolation.
- **Multiple viewers**: broadcaster maintains one `RTCPeerConnection` per `viewerId`; a single viewer's failure must not tear down the others.
- **Tab backgrounded on iOS**: since Safari can suspend timers, only the AudioWorklet (which runs on the audio rendering thread) is relied upon to keep producing sound; anything UI-thread-dependent (visualizer, FFT) is explicitly paused.

---

## 7. Security Notes

- 6-digit PINs (100,000–999,999 / 900,000 combinations) are convenient but brute-forceable; consider rate-limiting `join-receiver` attempts per IP and/or shortening `ROOM_TTL`.
- WebRTC media/data channels are encrypted (DTLS-SRTP) by default; the Socket.IO fallback relay should run over `wss://` (TLS), not plain `ws://`, since it carries raw audio in the clear otherwise.

---

## 8. v5.0.0 Studio & Enterprise Pipeline Flows

### 8.1 Studio Room Acoustic Calibration (Sonar Chirp Loopback Flow)
```mermaid
sequenceDiagram
    participant U as User / UI
    participant AC as AudioContext (Oscillator)
    participant MIC as Microphone Capture
    participant DSP as Wasm/JS Calibration Math
    participant W as HighFidelityPCMPlayer Worklet

    U->>AC: Click "Calibrate Room" (Start 20Hz-20kHz Log Chirp)
    AC->>MIC: Acoustic Waveform Emitted -> Speaker -> Room -> Microphone
    MIC->>DSP: Record 2.5s Audio Buffer Response
    DSP->>DSP: Calculate FFT Peak / Notch Ratios vs Target Flat Response
    DSP->>W: Send `RoomCorrectionFilter` Biquad Coefficients (`a0..a2, b0..b2`)
    W->>W: Apply 6-Band Cascaded Biquad EQ to Audio Stream
```

### 8.2 O(1) Local Subnet UDP Multicast & Native Daemon Bridge
```mermaid
graph TD
    subgraph BroadcasterNode["Broadcaster Studio Engine"]
        E1[HighFidelityPCMExtractor] -->|Hybrid Opus/PCM or Float32| S1[hifi-server / UDP Multicast Socket]
    end

    subgraph MulticastLAN["LAN Multicast (239.255.0.1:41234)"]
        S1 -->|Single UDP Packet Fan-Out| M1((Multicast Group))
    end

    subgraph DesktopClient["Receiver / Desktop Node"]
        M1 -->|UDP Datagram / WebSocket| R1[receiver.html / Tauri App]
        R1 -->|Local Bridge ws://127.0.0.1:3001| D1[hifi-streamer-daemon (Rust)]
        D1 -->|cpal shared-mode output, 32-sample buffer| DAC[Hardware DAC / Speaker Output]
    end
```

## 9. v5.0.0 All-In-One Wasm & Rust High-Performance Flows

### 9.1 Zero-GC WebAssembly SIMD Worklet Processing Loop
```mermaid
sequenceDiagram
    participant AW as AudioWorklet Thread (`pcm-player.js`)
    participant Wasm as Wasm SIMD Memory (`dsp-kernel.wasm`)
    participant DAC as Browser Audio Destination

    AW->>Wasm: `dspkernel_set_read_idx(ptr, readIdx)`
    AW->>Wasm: `dspkernel_process_batch_playback(ptr, outL, outR, frames, ratio, useSinc)`
    Wasm->>Wasm: Execute 6-Point Lagrange / Sinc & True-Peak Limiter in Linear Memory
    Wasm-->>AW: Return zero-copy SIMD evaluated stereo frames
    AW->>DAC: Push output buffers directly to audio driver without GC allocations
```

### 9.2 Rust Axum / Socket2 Zero-Delay Signaling & Multicast QoS
```mermaid
graph LR
    subgraph Client["Web / Desktop Client"]
        B[Broadcaster App] -->|WebSocket / HTTP API| RS[Rust Axum Server `hifi-server`]
    end
    subgraph RustEngine["Async Rust High-Performance Backend"]
        RS -->|Socket2 TCP_NODELAY + 1MB Buffer| TCP[Zero-Coalescing Signaling Socket]
        RS -->|SharedArrayBuffer Support| COOP[COOP / COEP Cross-Origin Headers]
        RS -->|IP_TOS = 0xB8 Voice QoS| UDP[UDP Multicast Local LAN Engine]
    end
```

---

## 10. v6.0.0 Architecture Upgrades Flow

### 10.1 Wasm Offscreen Background Worker Pool & Zero-Copy IPC Ring (`dsp-worker.js`)
```mermaid
sequenceDiagram
    participant NET as Network Listener (`receiver.html`)
    participant POOL as Wasm Linear Memory Slab Allocator (`packet_pool.rs`)
    participant WORKER as Background Offscreen Worker (`dsp-worker.js`)
    participant SAB as SharedArrayBuffer (Cache-Aligned Ring)
    participant WORKLET as AudioWorklet Thread (`pcm-player.js`)

    NET->>POOL: `acquire_next_slot()` -> returns `slotId` and exact byte offset (`1500 bytes`)
    NET->>POOL: `TypedArray.set(packet)` direct to linear memory (`wasmMemory.buffer`)
    NET->>WORKER: `postMessage({ command: 'decode_and_push', slotId })`
    WORKER->>POOL: `worker_decode_and_push(slotId)` (SIMD decoding + room calibration)
    WORKER->>SAB: Atomics atomic ring push into `SharedArrayBuffer`
    WORKER->>POOL: `release_slot(slotId)` -> returns slot to circular linear memory pool
    WORKLET->>SAB: Lock-free read via `Atomics.load()` directly into DAC output buffers
```

### 10.2 Continuous PPM ASRC PLL & Network QoS Coordinator Flow
```mermaid
graph TD
    subgraph TelemetryLayer["Network QoS Coordinator (`path_coordinator.js`)"]
        T1[Arriving Datagram Sequence & Arrival Delta] -->|EMA Jitter + Loss Rate| QC[PathCoordinator Evaluation Engine]
        QC -->|Loss <= 0.5% & Jitter <= 3ms| T_ULTRA[Tier 1: 32-bit Float Native / 0% FEC / 128-sample buffer]
        QC -->|Loss 0.5% - 2.5% or Jitter 3-10ms| T_STUDIO[Tier 2: 24-bit Studio PCM / 1:2 XOR Parity / Triplet Redundancy]
        QC -->|Loss > 2.5% or Jitter > 10ms| T_SAFE[Tier 3: Hybrid Opus Base + PCM Residual / 1:1 High FEC]
    end

    subgraph ResamplingEngine["Continuous ASRC Engine (`asrc.rs`)"]
        QC -->|PPM Phase Error Estimation| DLL[Kalman DLL Phase Tracker]
        DLL -->|Dynamic Phase Increment| ASRC[AsrcPllEngine: 64-Phase Windowed Sinc Filter Table]
        ASRC -->|Absorbs ±200 PPM Crystal Drift Continuously| OUT[Bit-Perfect Zero-Dropout Audio Output]
    end
```

---

## 11. v7.0.0 E2EE & Tauri v2 Flow

### 11.1 Per-Room E2EE Key Generation & Decryption Sequence
```mermaid
sequenceDiagram
    autonumber
    actor Broadcaster as Broadcaster Host (UI)
    participant Extractor as pcm-extractor.js (Worklet)
    participant Relay as hifi-server (Signaling)
    actor Receiver as Receiver Client (UI)
    participant Player as pcm-player.js (Worklet)

    Broadcaster->>Broadcaster: Generate 256-bit key via window.crypto.getRandomValues()
    Broadcaster->>Broadcaster: Build share URL with fragment: https://.../receiver.html#key=KEY
    Broadcaster->>Extractor: postMessage({ type: 'set-e2ee-key', key })
    Extractor->>Extractor: Initialize AudioCrypto Wasm instance
    Receiver->>Receiver: Load URL, extract KEY from window.location.hash
    Receiver->>Player: postMessage({ type: 'set-e2ee-key', key })
    Player->>Player: Initialize AudioCrypto Wasm instance
    Extractor->>Relay: Transmit Encrypted Payload (Ciphertext + 8B Nonce + 16B Tag)
    Note over Relay: Relay sees only ciphertext (Hash fragment #key= is never sent in HTTP)
    Relay->>Player: Forward Encrypted Datagram
    Player->>Player: AudioCrypto.decrypt_frame() -> Verify Monotonic Nonce & Tag
    Player->>Player: Decode PCM -> Feed SPSC Ring
```

---

## 12. v8.0.0 The Rank 1 Native Engine Flow

### 12.1 Tauri Thin-Client Hardware Interception
This diagram illustrates how the `receiver.html` thin-client dynamically detects if it is running inside the natively compiled Tauri mobile/desktop app. If it is, it bypasses the browser sandbox entirely and hooks directly into the host OS hardware via the Rust daemon IPC.

```mermaid
sequenceDiagram
    autonumber
    participant UI as receiver.html (TypeScript)
    participant IPC as Tauri IPC (window.__TAURI__)
    participant Daemon as hifi-streamer-daemon (Rust)
    participant HW as OS Hardware Mixer (ASIO / CoreAudio)
    
    UI->>UI: Check environment (`if (window.__TAURI__)`)
    alt Native App Detected
        UI->>UI: Halt WebRTC / WebTransport allocations
        UI->>IPC: invoke('start_native_audio', { pin: activePin })
        IPC->>Daemon: Route command to local Rust backend
        Daemon->>Daemon: Initialize 64-bit Double Precision DSP (`rubato`)
        Daemon->>HW: Open Exclusive `cpal` Output Stream (< 0.5ms buffer)
        Daemon-->>UI: Return IPC Success ("ASIO bypass engaged")
        UI->>UI: Update UI to "Native Mode" (Hide diagnostic stats)
    else Standard Web Browser Detected
        UI->>UI: Fall back to WebTransport QUIC or WebRTC DataChannel
    end
```
