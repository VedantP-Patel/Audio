# Backend Schema & Signaling Architecture ([BACKEND_SCHEMA.md](file:///d:/Audio/hifi-audio-streamer/documents/BACKEND_SCHEMA.md))
## HiFi Audiophile & Esports Real-Time Audio Streamer

**Backend Engine:** Async Rust Axum + `wtransport` (HTTP/3 QUIC) + Socket2 QoS ([hifi-server](file:///d:/Audio/hifi-audio-streamer/hifi-server/))  
**Signaling Protocol:** JSON over WebSocket (`ws://` / `wss://`)  
**Audio Transport Protocol:** HTTP/3 WebTransport (QUIC Datagrams on port 4433), WebRTC DataChannel Binary, Native UDP (`0.0.0.0:41234`), and Engine.io Raw Binary WebSocket Fallback  
**Protocol Version:** `9.0.0`

---

## 1. In-Memory State & Registry Architecture (`hifi-server/src/main.rs`)

The server manages concurrent lock-free and `RwLock`-protected registries to coordinate pairing, telemetry, and zero-copy packet relay:

```rust
pub struct AppState {
    pub clients: Arc<RwLock<HashMap<String, ClientInfo>>>,
    pub broadcasters: Arc<RwLock<HashMap<String, BroadcasterInfo>>>,
    pub receivers: Arc<RwLock<HashMap<String, ReceiverInfo>>>,
    pub rooms: Arc<RwLock<HashMap<String, RoomInfo>>>,
    pub udp_socket: Option<Arc<tokio::net::UdpSocket>>,
    pub native_listeners: Arc<RwLock<HashMap<SocketAddr, Instant>>>,
    pub ip_rate_limiter: Arc<RateLimiter<IpAddr, ...>>,
    pub prometheus_handle: PrometheusHandle,
}
```

---

## 2. HTTP/3 WebTransport Protocol Specification (`hifi-server/src/webtransport.rs`)

Modern browsers (Chrome, Edge, Android Chrome) establish a dedicated QUIC session to the WebTransport server on UDP port `4433`:

### 2.1 Connection URL Schema
- **Broadcaster:** `https://<host>:4433/transport/<room_pin>/<session_id>?role=broadcaster`
- **Receiver:** `https://<host>:4433/transport/<room_pin>/<session_id>`

### 2.2 Datagram Lifecycle & Routing
1. **Receiver Connection:** The receiver initiates a WebTransport session. The server stores the active `wtransport::Connection` in the `WT_RECEIVERS` map keyed by `session_id`.
2. **Broadcaster Datagram Loop:** When the broadcaster sends an uncompressed audio datagram via `connection.send_datagram()`, the server immediately routes the datagram into the corresponding receiver's QUIC connection.
3. **Zero TCP Head-of-Line Blocking:** If a packet is lost in transit, subsequent audio frames are never delayed by retransmission.

---

## 3. Signaling Protocol Events (WebSockets)

| Event Name | Direction | Payload | Description |
| :--- | :--- | :--- | :--- |
| **`join-broadcaster`** | Broadcaster → Server | `{ pin?: string, token?: string }` | Registers broadcaster, claims or creates 6-digit PIN, starts room session. |
| **`broadcaster-registered`** | Server → Broadcaster | `{ pin: string, token: string }` | Confirms registration and returns the active room PIN. |
| **`join-receiver`** | Receiver → Server | `{ pin: string, sessionId: string }` | Joins room identified by PIN; reconciles session ID for instant reconnects. |
| **`receiver-registered`** | Server → Receiver | `{ id: string, sessionId: string, connType: string }` | Confirms pairing and returns network interface classification. |
| **`broadcaster-offer`** | Broadcaster → Server → Receiver | `{ target: string, offer: RTCSessionDescriptionInit, broadcasterPubKey: string, encryptedMasterKey: string }` | Forwards WebRTC SDP offer and E2EE ECDH public key. |
| **`viewer-answer`** | Receiver → Server → Broadcaster | `{ target: string, answer: RTCSessionDescriptionInit, receiverPubKey: string }` | Forwards WebRTC SDP answer and receiver's ECDH public key. |
| **`ice-candidate`** | Both → Server → Peer | `{ target: string, candidate: RTCIceCandidateInit }` | Relays ICE candidates for NAT traversal. |
| **`request-ice-restart`**| Receiver → Server → Broadcaster | `{ target: string }` | Triggers lightweight WebRTC ICE renegotiation on connection drops. |

---

## 4. RESTful API Endpoints

- **`GET /api/status`**: System health check, active broadcasters, and connected receiver counts.
- **`GET /api/network-info`**: Discovers all active IPv4 interfaces (Wi-Fi, Ethernet, USB RNDIS) for client QR code generation.
- **`GET /api/qr`**: Generates PNG QR code images dynamically for instant mobile pairing.
- **`GET /api/receivers`**: Live list of connected receivers with latency, bitrate, and transport protocol.
- **`GET /metrics`**: Prometheus metrics for active streams, packet rates, and buffer underruns.
