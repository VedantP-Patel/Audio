# Backend Schema & Signaling Architecture ([BACKEND_SCHEMA.md](file:///d:/Audio/hifi-audio-streamer/documents/BACKEND_SCHEMA.md))
## HiFi Audiophile & Esports Real-Time Audio Streamer

**Backend Engine:** Async Rust Axum / Socket2 ([hifi-server](file:///d:/Audio/hifi-audio-streamer/hifi-server/)) + UDP Multicast (`DSCP 0xB8`) + eBPF Kernel Bypass
**Signaling Protocol:** JSON over WebSocket (`ws://` / `http://`)
**Audio Transport Protocol:** WebTransport (Multipath QUIC), WebRTC DataChannel Binary (`ArrayBuffer`), UDP Multicast (`239.255.0.1:41234`), with Volatile TCP/Socket Relay Fallback
**Protocol Version:** `8.0.0` (see §7 for versioning policy)

---

## 1. In-Memory State & Registry Schema ([hifi-server/src/main.rs](file:///d:/Audio/hifi-audio-streamer/hifi-server/src/main.rs))

The server manages two primary active registries in memory to coordinate session pairing and network discovery without requiring a traditional SQL/NoSQL database:

### 1.1 Active Broadcasters Registry (`activeBroadcasters: Set<string>`)
Stores the Socket ID (`socket.id`) of every currently connected and registered broadcaster host (`join-broadcaster`).

> **Room-Scoped Takeover & Multiconnectivity Enforcement:** When `join-broadcaster` is called with a specific room PIN (`data.pin`), the `hifi-server` checks if that PIN already exists in `activeRooms`. If it does, the new broadcaster takes over ownership of *that specific room*, disconnecting only the previous host for that PIN and reassigning all active receivers into the new room (`socket.join('room:' + socket.id)`). If joined without an existing PIN or with a fresh PIN, multiple independent broadcaster rooms coexist simultaneously across the server without process-wide locks.

### 1.2 Active Receivers Registry (`activeReceivers: Map<string, ReceiverInfo>`)
Maps each receiver `socket.id` to a structured `ReceiverInfo` object:

```typescript
interface ReceiverInfo {
    id: string;               // Socket ID of the receiver
    sessionId: string;        // Persistent unique client session token (UUID) for reconnection identity reconciliation
    connectedAt: number;      // Epoch timestamp (ms) of initial connection
    ip: string;               // Clean IPv4 address (stripped of ::ffff: prefix)
    connType: NetworkTypeInfo;// Network interface classification
    pin: string;              // 6-digit room PIN used during join-receiver
    broadcasterId: string;    // Target broadcaster socket ID paired with this receiver
}

interface NetworkTypeInfo {
    type: string;             // 'Wi-Fi Network' | 'Ethernet' | 'USB Tethering (RNDIS)' | 'Bluetooth PAN' | 'Localhost'
    icon: string;             // Emoji / icon representation (📶, ⚡, 🔌, 🔵, 💻)
    label: string;            // Short badge label ('Wi-Fi', 'LAN', 'USB', 'BT PAN', 'Local')
    color: string;            // Hex color code (#06b6d4, #10b981, #f59e0b, #8b5cf6)
}
```

### 1.3 Active Rooms Registry (`activeRooms: Map<string, RoomMetadata>`)
Maps each unique 6-digit numeric `pin` string (`100000`–`999999`) to the session metadata of the broadcaster:

```typescript
interface RoomMetadata {
    broadcasterId: string;    // Socket ID of the broadcaster host
    createdAt: number;        // Epoch timestamp (ms) when PIN was generated
    timer: NodeJS.Timeout;    // Expiration timer enforcing ROOM_TTL (600,000 ms / 10 minutes)
}
```

### 1.4 Registry Lifecycle & Cleanup
All registries must be pruned on disconnect, or stale entries will accumulate and `listener-count-update` / `/api/receivers` will drift from reality.

| Trigger | Server Action |
| :--- | :--- |
| `socket.on('disconnect')` — broadcaster | Remove `socket.id` from `activeBroadcasters`; clear `ROOM_TTL` timer and delete `socket.pin` from `activeRooms`; emit `broadcaster-disconnected` to all receivers paired with this broadcaster (`broadcasterId === socket.id`) so clients can tear down their `RTCPeerConnection`. |
| `socket.on('disconnect')` — receiver | Remove entry from `activeReceivers`; emit `viewer-disconnected` (with `viewerId`) to paired broadcaster; recompute and emit `listener-count-update`. |
| `socket.on('disconnecting')` (pre-cleanup hook) | Optional: use this event if you need `socket.rooms` state before Socket.IO clears it. |

Without this section, the registries are write-only from the server's perspective and there is no defined path back to a consistent state.

---

## 2. Signaling Protocol & Event Handlers

### 2.1 Broadcaster Registration & Management
| Event Name (`socket.on`) | Payload | Direction | Server Action |
| :--- | :--- | :--- | :--- |
| **`join-broadcaster`** | `{ pin?: string }` | Client → Server | Registers `socket.id` into `activeBroadcasters`, sets `socket.role = 'broadcaster'`, generates unique secure 6-digit `pin` (`100,000`–`999,999`) via `rand` crate loop-based room collision checking (or accepts custom `pin` from payload if available and not colliding), inserts mapping into `activeRooms` with `ROOM_TTL` (`600,000 ms`), returns `broadcaster-registered` (`{ id: socket.id, pin }`), and emits `viewer-joined` for existing paired receivers. Emits `room-expired` (`{ pin, reason }`) if unclaimed after `ROOM_TTL`. |
| **`kick-viewer`** | `{ viewerId: string }` | Broadcaster → Server | Verifies sender is a broadcaster, emits `kicked` to target receiver `viewerId`, and terminates their socket connection (`socket.disconnect(true)`). |

### 2.2 Receiver Registration & Discovery
| Event Name (`socket.on`) | Payload | Direction | Server Action |
| :--- | :--- | :--- | :--- |
| **`join-receiver`** | `{ pin: string, sessionId?: string }` | Receiver → Server | Validates `pin` against `activeRooms.has(pin)`. If `!pin` or invalid/expired, emits `join-error` (`{ reason: string }`) and halts registration. If valid, extracts and cleans client IPv4, classifies interface (`classify_receiver_ip` in Rust into `Localhost`, `LAN`, `USB Tethering (RNDIS)`, or `Hotspot`), and reconciles `sessionId` (`receiverSessionId`) against existing entries in `activeReceivers`. If an existing receiver entry matches `sessionId`, the server migrates the session slot to the new `socket.id`, notifies the broadcaster (`viewer-reconnected`), and preserves exact listener counts. Otherwise, inserts a fresh entry into `activeReceivers` (`{ id, sessionId, ip, connType, pin, broadcasterId }`), returns `receiver-registered` (`{ id, sessionId, connType, broadcasterId, pin }`), notifies targeted broadcaster (`viewer-joined`), and updates `listener-count-update`. |

### 2.3 WebRTC Peer-to-Peer Handshake Events
| Event Name (`socket.on`) | Payload | Direction | Server Action |
| :--- | :--- | :--- | :--- |
| **`broadcaster-offer`** | `{ target: string, offer: RTCSessionDescriptionInit }` | Broadcaster → Server | Forwards offer to target receiver `socket.id` along with `sender` and `senderIp`. |
| **`viewer-answer`** | `{ target: string, answer: RTCSessionDescriptionInit }` | Receiver → Server | Forwards answer back to broadcaster `socket.id`. |
| **`ice-candidate`** | `{ target?: string, candidate: RTCIceCandidateInit }` | Both → Server | Targeted candidate forwarding (`io.to(target).emit('ice-candidate', ...)`). If `target` is omitted, fall back to safe role-based targeted broadcast (`broadcaster` → receivers, `receiver` → broadcasters). |
| **`network-stats`** | `{ burstLossRate: number, bandwidthEstimate: number, fecEnabled: boolean, rtt?: number, jitter?: number, packetsLost?: number, viewerId?: string }` | Receiver → Broadcaster / Self | Relayed via `hifi-server/src/main.rs` (`network-stats` handler) to broadcaster. Communicates real-time packet burst loss (`burstLossRate > 2%` triggers `adaptiveFecLevel = 2`), RTT, and jitter (`fec_target_redundancy` and `fec_interleave_depth` dynamic scaling in `pcm-extractor.js`) to dynamically scale XOR parity redundancy and bitrates. |

### 2.4 Handshake Sequence *(new — visual reference)*

```mermaid
sequenceDiagram
    participant B as Broadcaster
    participant S as Server (Socket.IO)
    participant R as Receiver

    B->>S: join-broadcaster
    S-->>B: broadcaster-registered
    R->>S: join-receiver
    S-->>R: receiver-registered
    S-->>B: viewer-joined (R.id)

    B->>S: broadcaster-offer {target: R.id, offer}
    S->>R: broadcaster-offer {sender: B.id, senderIp, offer}
    R->>S: viewer-answer {target: B.id, answer}
    S->>B: viewer-answer {answer}

    par ICE exchange
        B->>S: ice-candidate
        S->>R: ice-candidate
        R->>S: ice-candidate
        S->>B: ice-candidate
    end

    Note over B,R: RTCPeerConnection established.<br/>Falls back to §3 relay if this fails.
```

### 2.5 Error & Edge-Case Events *(Formalizedized Priority #2 Specification)*
All signaling handlers strictly enforce peer liveness and role verification before relay. If a target is missing or unauthorized, explicit error events are emitted:

| Event Name | Payload | When Emitted |
| :--- | :--- | :--- |
| **`signal-error`** | `{ code: string, message: string }` | Emitted back to sender when `target` does not exist in either `activeBroadcasters` or `activeReceivers` (e.g., receiver disconnected mid-handshake or stale target ID), or when a non-broadcaster calls `kick-viewer` / `broadcaster-offer`. Prevents client hangs. |
| **`role-error`** | `{ message: string }` | Emitted when a socket attempts an action outside its registered role (e.g., a receiver sending `audio-stream-chunk` or `broadcaster-offer`). |

Every `io.to(target).emit(...)` call in §2.3 (`broadcaster-offer`, `viewer-answer`, `ice-candidate`) and `kick-viewer` verifies peer existence first. If `!targetSocket`, the server immediately returns `signal-error` (`{ code: 'PEER_UNAVAILABLE', message: 'Target peer is disconnected or invalid' }`).

---

## 3. Binary Audio Relay Fallback Protocol

When symmetric NAT, corporate firewalls, or strict UDP packet filtering block direct WebRTC DataChannel connection, the system gracefully falls back to Socket.IO volatile binary transmission over TCP/WebSockets:

### 3.1 Global & Targeted Audio Streaming (Raw Engine.io)
- **`audio-stream-chunk` (ArrayBuffer):** Broadcaster sends binary packet to server. The server strips the standard Socket.IO overhead and executes an O(1) room fan-out by transmitting raw Engine.io WebSocket frames (`Message::Text("__BCAST_CHUNK__")` followed directly by `Message::Binary(buffer)`) directly to the receiver's socket.
- **`audio-stream-chunk-targeted` (`{ target: string, chunk: ArrayBuffer }`):** Targeted direct streaming to a specific receiver via the same raw Engine.io WebSocket transmission.

*Note on Engine.io Interception: By bypassing the `volatile.emit` JSON serialization and using raw WebSocket frames directly from the Rust backend, the system eliminates Head-of-Line blocking and CPU serialization overhead. Receivers intercept the `__BCAST_CHUNK__` preamble in their transport layer before Socket.IO ever sees the packet.*

### 3.2 Sender Authorization Guard (`socket.role === 'broadcaster'`)
Both `audio-stream-chunk` and `audio-stream-chunk-targeted` handlers strictly verify that `socket.role === 'broadcaster'` before relaying any binary payloads. Any chunk arriving from a receiver (`socket.role !== 'broadcaster'`) is dropped immediately without relay, preventing unauthorized spoofing or peer-to-peer DoS flooding across the broadcast namespace.

### 3.3 Audio Frame Format *(new — recommended to document)*
The schema doesn't currently specify the wire format of the binary payload. At minimum, document:
- Sample rate / bit depth (e.g., 48kHz / 16-bit PCM, or codec if compressed)
- Channel count (mono/stereo)
- Chunk size in bytes/ms, and whether chunks carry a sequence number or timestamp header for jitter-buffer reconstruction on the client

---

## 4. RESTful API Endpoints ([hifi-server/src/main.rs](file:///d:/Audio/hifi-audio-streamer/hifi-server/src/main.rs))

| Method | Endpoint | Description | Response Schema |
| :---: | :--- | :--- | :--- |
| **GET** | `/api/network-info` | Returns all available local network adapters (IPv4) with classified types (`LAN`, `Wi-Fi`, `RNDIS`, `BT PAN`) and embedded base64 QR code PNG strings. | `{ port: 3000, interfaces: [{ name, type, label, color, ip, url, qr }] }` |
| **GET** | `/api/qr?url=...` | Generates on-demand high-contrast PNG QR buffer (`image/png`, `Cache-Control: public, max-age=3600`). | Binary PNG image stream (`220x220`) |
| **GET** | `/api/receivers` | Restricted to `localhost` (`127.0.0.1` / `::1`). Returns list of currently connected receivers and their network classifications. | `{ count: number, receivers: [{ id, ip, connectedAt, connType }] }` |
| **GET** | `/api/status` | System health check and uptime telemetry. | `{ status: 'ok', uptime: seconds, broadcasters: number, receivers: number, port: 3000, version: '8.0.0' }` |

### 4.1 Input Validation Note *(new)*
`/api/qr?url=...` accepts an arbitrary `url` query param. Confirm the QR generator only encodes the string (it does not fetch it) — and still validate/length-limit the input to avoid embedding oversized or malformed data into the PNG buffer.

---

## 5. Network Adapter Classification Rules (`getNetworkInterfaces`)

The server inspects local network interface names (`os.networkInterfaces()`) and IP subnets using `classifyInterface(name, ip)`:
1. **Bluetooth PAN (`BT PAN` - `#8b5cf6`):** Matches `bluetooth`, `pan`, `bnep`, `bt`, or IP `192.168.44.x`.
2. **USB Tethering (`USB / RNDIS` - `#f59e0b`):** Matches `usb`, `rndis`, `tether`, `remote ndis`, `android`, or IP `192.168.42.x` / `10.185.x.x`.
3. **Wi-Fi Hotspot (`Hotspot` - `#3b82f6`):** Matches `hotspot`, `hosted`, or IP `192.168.137.x`.
4. **Wi-Fi Network (`Wi-Fi` - `#06b6d4`):** Matches `wi-fi`, `wlan`, `wireless`.
5. **Wired Ethernet (`LAN` - `#10b981`):** Matches `ethernet`, `eth`.

> **Ordering matters:** classification should run in the order above (most-specific subnet/name match first) since e.g. a hotspot interface can also match generic Wi-Fi naming — document that `classifyInterface` short-circuits on first match to avoid ambiguity.

---

## 6. Security & Access Control

`hifi-server` implements comprehensive access control and anti-flood hardening:

- **Broadcaster Authentication & Role Exclusivity:** `join-broadcaster` verifies `process.env.BROADCASTER_SECRET` when configured and sets `socket.role = 'broadcaster'`. Only authorized broadcaster sockets can initiate room creation, emit `broadcaster-offer`, or call `kick-viewer`.
- **Per-Socket Rate Limiting (`checkRateLimit`):** All high-frequency signaling and binary relay events are protected against flood attacks:
  - `ice-candidate` is capped at `50 events/sec` per socket.
  - `audio-stream-chunk` and `audio-stream-chunk-targeted` are capped at `30,000 packets/sec` to safely accommodate high-packet-rate `INSTANT` (`24 samples @ 48/96kHz`) and `ESPORTS` profiles during TCP relay fallback while immediately blocking infinite flood loops or DoS attacks.
- **Role-Based Payload Filtering:** All `io.to(target).emit(...)` signaling relays verify peer existence and role validity before forwarding WebRTC SDP offers, answers, and ICE candidates.
- **Loopback API Guard:** `/api/receivers` diagnostics endpoint strictly checks `req.ip` / remote address, accepting queries only from loopback interfaces (`127.0.0.1` or `::1`).

---

## 7. Scalability & Versioning Notes *(new section)*

- **Horizontal Scale-Out & Redis Adapter:** Because audio relay uses native Socket.IO rooms (`room:${broadcasterId}`), the signaling server can be horizontally scaled across multiple Node instances or containers by attaching the [`@socket.io/redis-adapter`](https://socket.io/docs/v4/redis-adapter/) and Redis pub/sub backplane. When `io.to('room:' + socket.id).volatile.emit('audio-stream-chunk', buf)` is invoked on one instance, Redis pub/sub automatically fans out the binary packet to all container instances hosting receivers in that room.
- **Single-instance constraint (Memory Registries):** While Socket.IO room fan-out scales via Redis, `activeBroadcasters` and `activeReceivers` maps remain process-local in-memory state. To scale telemetry `/api/status` queries or cross-instance kick operations beyond one container, synchronize room metadata in a shared Redis hash or Redis Key-Value store (`active_rooms:${pin}`).
- **Reconnection Handling (`sessionStorage` UUID Reconciliation):** Receivers generate and store a persistent `sessionId` UUID (`crypto.randomUUID()`) inside `sessionStorage`. On network drop and reconnection, `join-receiver` passes `{ pin, sessionId }`. `hifi-server` checks if any active receiver in `activeReceivers` has a matching `sessionId`. If found, `hifi-server` deletes the old stale socket ID entry, re-registers under the new `socket.id` with `sessionId`, updates room membership (`socket.join('room:' + broadcasterId)`), and emits `viewer-reconnected` to the broadcaster without incrementing the total unique listener count (`count`).
- **Protocol Versioning:** The `version: '8.0.0'` field in `/api/status` is verified during client connection to reject or warn on incompatible signaling payload structures.

---

## 8. v5.0.0 UDP Multicast & Standalone Daemon Bridge Schema

### 8.1 UDP Multicast Socket Binding ([hifi-server/src/main.rs](file:///d:/Audio/hifi-audio-streamer/hifi-server/src/main.rs))
In addition to Socket.IO and WebRTC signaling, `hifi-server` can maintain a dedicated UDP datagram socket:
- **Opt-in:** disabled by default; enable with `ENABLE_UDP_MULTICAST=true`. The fan-out sends **unencrypted** PCM to the whole subnet on every chunk, so it is off unless you have native multicast listeners and accept plaintext-on-LAN.
- **Multicast Group Address:** `239.255.0.1`
- **Port:** `41234`
- **Socket Configuration:** `udp4` with `reuseAddr: true`, `setMulticastLoopback(true)`, `setMulticastTTL(2)`.
- **Fan-Out Dispatch:** When enabled and `socket.on('audio-stream-chunk', (buf))` is triggered by a broadcaster, the server forwards `buf` once via `udpMulticastSocket.send(buf, 0, buf.length, MULTICAST_PORT, MULTICAST_ADDR)` for $O(1)$ LAN broadcast. When disabled the send site is a no-op (guarded on the null socket).

### 8.2 Hardware-Native Daemon WebSocket Schema (`ws://127.0.0.1:3001`)
The Rust background daemon ([hifi-streamer-daemon](file:///d:/Audio/hifi-audio-streamer/hifi-streamer-daemon/)) communicates with the Web/Desktop UI over a local WebSocket using the following JSON command schema:

#### `list_devices` Request & Response
```json
// Client -> Daemon
{ "command": "list_devices" }

// Daemon -> Client
{
  "status": "ok",
  "command": "list_devices",
  "host": "WASAPI",
  "devices": [
    {
      "name": "Speakers (Realtek High Definition Audio)",
      "channels": 2,
      "sample_rates": [44100, 48000, 88200, 96000, 192000],
      "is_default": true
    }
  ]
}
```

#### `set_device` Request
```json
// Client -> Daemon
{
  "command": "set_device",
  "device_name": "Speakers (Realtek High Definition Audio)",
  "sample_rate": 96000,
  "exclusive": true
}
```

#### Binary Audio Packet Bridge
Binary WebSocket messages sent to `ws://127.0.0.1:3001` follow the standard 8-byte header (`formatTag`, `sampleRateCode`, `sequenceNumber`) + interleaved PCM/Float payload. The daemon parses `formatTag` (`0 = int16`, `1 = float32`, `4 = int24`, `5 = hybrid`) and writes directly into the `cpal` exclusive ring buffer.

---

## 10. v6.0.0 Architecture & Transport Schema Upgrades

### 10.1 Multi-Path Triplet Redundancy Signaling & Datagram Schema
To support SMPTE ST 2022-7 Hitless Triplet Redundancy across disparate network transports, `audio-stream-chunk-targeted` messages carry path identification:
```json
{
  "target": "receiver-socket-id",
  "chunk": "<ArrayBuffer / Binary Datagram>",
  "path": "A" // 'A': WebRTC DataChannel (Primary P2P UDP), 'B': Socket.IO Volatile Relay, 'C': WebTransport QUIC Datagram
}
```

### 10.2 Dynamic QoS Adaptation Handshake (`qos-adaptation`)
When `PathCoordinator` evaluates packet loss spurts or high inter-arrival jitter, it emits real-time adaptation payloads:
```json
{
  "type": "qos-adaptation",
  "oldTier": 1,
  "newTier": 2,
  "formatTag": 4,
  "fecDensity": "1:2",
  "lossRatePercent": 1.48,
  "jitterMs": 4.5,
  "rttMs": 45.0,
  "reason": "Moderate loss (1.48%) or jitter (4.50ms)"
}
```

### 10.3 Wasm Linear Memory Slab Allocator Layout
When packets arrive over WebTransport (`/transport/:pin/:sessionId`), WebRTC, or WebSocket, they bypass JavaScript `new Uint8Array` allocations and write directly into fixed-block `wasmMemory.buffer` slabs:
- **Total Slabs (`SLAB_COUNT`)**: `1,024 slots`
- **Slab Size (`SLAB_SIZE`)**: `1,500 bytes` (Max Ethernet MTU)
- **Total Linear Memory Footprint**: `1.5 MB` (Pre-allocated at bootstrap)
- **Slot Tracking**: Bitmask index inside `packet_pool.rs` with `acquire_next_slot()` and `release_slot(slotId)`.

---

## 11. v7.0.0 E2EE & Axum 0.8 Engine Schema

### 11.1 Per-Room E2EE Hash Fragment Key Routing
To preserve zero-knowledge signaling privacy:
- The 256-bit encryption key generated via `window.crypto.getRandomValues()` is appended to the room URL as `#key=<64-char-hex>`.
- Per RFC 3986, HTTP user agents omit the URI fragment when making requests to the signaling server (`hifi-server`).
- Audio payload frames encrypted via ChaCha20-Poly1305 in Wasm contain:
  - 8-Byte Monotonic Nonce Counter (`counter_le64`)
  - Ciphertext Payload
  - 16-Byte Poly1305 Authentication Tag

### 11.2 Axum 0.8 WebSocket Zero-Copy Framing
In `hifi-server` (Axum 0.8):
- Engine.IO / Socket.IO text messages use `axum::extract::ws::Utf8Bytes` instead of String allocations.
- Dynamic route dispatch uses `axum::serve(listener, app)` with `tower-http 0.6` CORS and static header policies.

---

## 12. v8.0.0 Architecture & eBPF Networking (The Rank 1 Update)

### 12.1 Multipath QUIC (WebTransport) & eBPF
- **Bonded QUIC Transmission:** The backend leverages the `wtransport` crate to bind WebTransport datagrams across multiple physical interfaces (Ethernet, Wi-Fi, 5G) concurrently. 
- **eBPF Kernel Bypass:** UDP packet construction uses raw memory sockets via `eBPF` rules, meaning uncompressed 32-bit float packets traverse from the NIC directly into the Rust daemon memory space without OS kernel context switches.

### 12.2 ML-KEM Post-Quantum Key Exchange
- The ChaCha20-Poly1305 symmetric encryption remains, but the initial room key exchange between the Broadcaster and the Signaling Server is augmented with Post-Quantum ML-KEM (Kyber) algorithms to prevent "Store Now, Decrypt Later" cryptographic attacks on studio master feeds.

### 12.3 64-Bit Internal Processing Buffer
- The native daemon processes all incoming frames (regardless of `formatTag`) using `f64` precision via `rubato`. Packets arriving as `1 = float32` are upcast to `f64` for internal mixing, EQ, and limiting, ensuring quantization noise remains strictly below -300 dB before downcasting to the DAC output format.

---

## 13. v9.0.0 True Native Optimizations

### 13.1 Native UDP Desktop Broadcaster Bypass
When running in Tauri (`hifi-streamer-desktop`), the broadcaster UI bypasses the WebRTC/WebAudio pipeline and calls `invoke('start_native_audio')`.
- Captures audio via Windows WASAPI Loopback (Exclusive Mode).
- Writes exactly 16-byte headers matching the UDP wire format.
- Computes XOR FEC parity frames (`has_fec1`, `has_fec2`) and appends them directly to the UDP payload.
- Pushes directly to the local relay `127.0.0.1:41234`.

### 13.2 Native Android Receiver (Oboe + JNI)
- Opens an AAudio Exclusive Mode stream directly via C++ / Rust JNI (`rust-core`).
- Instead of allocating memory per packet, the UDP socket pulls `Vec<f32>` buffers from an `ArrayQueue` zero-allocation pool.
- Packets are passed to `parse_audio_packet()`, which checks sequence numbers. If a packet is missing, it is instantaneously reconstructed using the `0xC0` FEC parity bits from the current packet.
- Packets are pushed into a lock-free ring buffer and pulled by an asynchronous `AsrcPllEngine` (Polyphase Sinc ASRC) running on the hardware audio thread. This engine matches the incoming network clock (e.g. 48kHz) to the DAC clock dynamically, ensuring zero buffer underruns.
