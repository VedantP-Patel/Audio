# Application Workflow & Sequence Diagrams ([APP_FLOW.md](file:///d:/Audio/hifi-audio-streamer/documents/APP_FLOW.md))
## HiFi Audiophile & Esports Real-Time Audio Streamer

**Document Version:** 9.0.0  
**Status:** Production Ready (Studio & Native Edition)

---

## 1. End-to-End Audio Pipeline Architecture

```mermaid
graph TD
    subgraph BroadcasterNode["Broadcaster Host (PC / Mac)"]
        A[System Audio / WASAPI Loopback / DAW] --> B[Wasm SIMD DSP Kernel]
        B --> C[Rust WASM Broadcaster Engine]
        C -->|E2EE Encrypted 32-Bit Float Frames| D{Transport Selector}
    end

    subgraph NetworkTransport["Network Layer (LAN / Wi-Fi 6 / USB)"]
        D -->|Tier 1: Native UDP Socket| E[Native UDP Stream :41234]
        D -->|Tier 2: HTTP/3 QUIC Datagrams| F[WebTransport Server :4433]
        D -->|Tier 3: WebRTC DataChannel| G[Direct P2P DataChannel]
        D -->|Tier 4: TCP Fallback| H[Raw Engine.io WebSocket]
    end

    subgraph ReceiverNode["Receiver (Android Native / Web Browser / Desktop)"]
        E --> I[Oboe AAudio Exclusive DAC]
        F --> J[Web AudioWorklet Ring Buffer]
        G --> J
        H --> J
        J --> K[64-Tap SIMD Polyphase Sinc Resampler]
        K --> L[4x True-Peak ISP Limiter & Studio EQ]
        L --> M[Hardware Headphone / Speaker Output]
    end
```

---

## 2. Signaling Handshake & Multi-Tier Transport Flow

```mermaid
sequenceDiagram
    autonumber
    actor B_User as Broadcaster User
    participant B as Web/Desktop Broadcaster
    participant S as Rust Server (Axum + wtransport)
    participant R as Receiver (Web / Android)
    actor R_User as Mobile / Desktop Listener

    B_User->>B: Start Broadcaster
    B->>S: WebSocket emit('join-broadcaster')
    S-->>B: emit('broadcaster-registered', { pin, token })
    B->>B: Render 6-Digit PIN & QR Code

    R_User->>R: Open Receiver & Enter PIN / Scan QR
    R->>S: WebSocket emit('join-receiver', { pin, sessionId })
    S-->>R: emit('receiver-registered', { id, sessionId, connType })
    S->>B: emit('viewer-joined', { viewerId, sessionId, connType })

    alt Native Android Client (Tier 1)
        R->>S: UDP Discovery Ping (:41234)
        B->>R: Direct Native UDP Audio Stream (AAudio Exclusive Mode)
    else Browser Client - WebTransport Supported (Tier 2)
        B->>S: WebTransport Connect (`/transport/pin/sessionId?role=broadcaster`)
        R->>S: WebTransport Connect (`/transport/pin/sessionId`)
        B->>S: send_datagram(audio_packet)
        S->>R: send_datagram(audio_packet) [Zero-Copy QUIC]
    else Browser Client - WebRTC DataChannel (Tier 3)
        B->>S: emit('broadcaster-offer', { offer, broadcasterPubKey })
        S->>R: emit('broadcaster-offer', { offer, broadcasterPubKey })
        R->>S: emit('viewer-answer', { answer, receiverPubKey })
        S->>B: emit('viewer-answer', { answer, receiverPubKey })
        B->>R: WebRTC DataChannel.send(audio_packet)
    else Strictly Filtered Network (Tier 4 Fallback)
        B->>S: emit('audio-stream-chunk-targeted', { target, chunk })
        S->>R: Raw Engine.io `Message::Binary` over TCP
    end
```

---

## 3. Disconnect & Cleanup State Machine

1. **Broadcaster Disconnect:** Server clears active room, notifies all receivers via `broadcaster-disconnected`, and closes WebTransport connections.
2. **Receiver Disconnect:** Server removes receiver from `activeReceivers`, notifies broadcaster via `viewer-disconnected`, and prunes the WebTransport session from `WT_RECEIVERS`.
3. **Network Glitch / Reconnection:** When a receiver reconnects with the same `sessionId`, the server instantly reconciles the session slot without dropping the stream.
