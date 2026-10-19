# Phase 0 — System Architecture Analysis

> **Status: COMPLETE**
> Next: Phase 1 — Aggressive Problem Finding

---

## What the Application Does

**HiFi Audio Streamer** (v9.0.0, repo: `Studio-Sadola/flexaudio`) is a **low-latency, hi-fi audio casting system**. It streams audio from a Windows/macOS/Linux PC (broadcaster) to Android devices and web browsers (receivers) over LAN, Wi-Fi hotspot, USB tethering, or the internet.

Primary goal: eliminate Bluetooth's 100–300 ms latency and quality degradation. Target: sub-20 ms, full-fidelity audio.

It is **not** a music streaming service. It is a real-time audio monitor/cast.

---

## Component Map

```
hifi-audio-streamer/           ← Cargo workspace root
├── hifi-core/                 ← Shared Rust audio library (native + WASM)
│   └── src/
│       ├── dsp.rs             ← DSP engine, jitter buffer, EQ, limiter, spectrum
│       ├── packet.rs          ← RTP build/parse, XChaCha20 E2EE, FEC extraction
│       ├── codec.rs           ← Opus encoder/decoder, FLAC encode/decode
│       ├── asrc.rs            ← Async Sample Rate Converter (rubato sinc PLL)
│       ├── jitter.rs          ← Packet-level jitter buffer (BTreeMap + playout timing)
│       ├── rtcp.rs            ← RTCP NACK encode/decode
│       └── fec.rs             ← Reed-Solomon FEC encoder (no decoder)
│
├── hifi-server/               ← Rust async server (Tokio + Axum)
│   └── src/
│       ├── main.rs            ← Server entry, WASAPI loopback thread, UDP relay
│       ├── signaling.rs       ← WS signaling (Socket.IO-compatible), room management
│       ├── webtransport.rs    ← HTTP/3 WebTransport (wtransport, port 4433)
│       ├── state.rs           ← AppState (DashMap rooms/clients/receivers)
│       ├── qos.rs             ← UDP multicast (DSCP EF, port 41234)
│       └── stun.rs            ← Public IP discovery via STUN
│
├── hifi-streamer-desktop/     ← Tauri v2 desktop app (Rust + WebView)
│   └── src/lib.rs             ← WASAPI loopback, ECDH, ASRC, RTP, UDP/TCP send
│
├── native-receiver/           ← Android app (Kotlin + Rust JNI)
│   ├── app/.../kotlin/        ← Compose UI, AudioEngine, AudioService, NetworkDiscovery
│   └── rust-core/src/lib.rs   ← JNI bridge: Oboe audio, UDP/TCP recv, DSP pipeline
│
├── dsp-kernel/                ← Rust→WASM DSP module for browser
├── wasm-broadcaster/          ← WASM broadcaster helper
├── wasm-pcm-extractor/        ← WASM PCM extraction
└── src/                       ← TypeScript frontend (Vite)
    ├── main-broadcaster.ts    ← Browser broadcaster (102 KB)
    ├── main-receiver.ts       ← Browser receiver (163 KB)
    └── audio/, workers/, dsp/, ui/, network/
```

---

## Platforms

| Platform | Role | Stack |
|---|---|---|
| Windows | Broadcaster | Tauri v2, CPAL, WASAPI loopback |
| macOS | Broadcaster | Tauri v2, CPAL, CoreAudio loopback |
| Linux | Broadcaster | Tauri v2, CPAL, ALSA/PipeWire |
| Web Browser | Broadcaster + Receiver | TypeScript, Web Audio API, WASM |
| Android (arm64-v8a, armeabi-v7a) | Receiver | Kotlin Compose, Rust JNI, Oboe/AAudio |
| Server (Linux/Windows) | Relay + Signaling | Rust, Tokio, Axum |

---

## Audio Pipeline

### Desktop Broadcaster

```
System Audio Device
    ↓ WASAPI loopback (CPAL default_output_device, loopback)
    ↓ CPAL AudioInputStream callback  (f32 PCM, device native rate)
    ↓ ASRC (rubato sinc — only for Opus, converts to 48 kHz)
    ↓ Format conversion:
        float32  → passthrough f32
        float64  → upconvert f32→f64
        int24    → truncate to 24-bit
        int16    → truncate to 16-bit
        opus     → Opus encoder (96 kbps gaming / 256 kbps music)
        flac     → FLAC encoder (libflac-rs, 24-bit)
    ↓ TPDF dithering (pre-computed 65536-entry LCG table)
    ↓ RTP packet (32-byte header, optional XChaCha20Poly1305 E2EE)
    ↓ crossbeam_channel bounded(1024) → network send thread
    ↓ UDP send_to() each target  OR  TCP write_all() with 4-byte length prefix
```

### Browser Broadcaster

```
getUserMedia() / getDisplayMedia()
    ↓ Web Audio API SourceNode
    ↓ PCMExtractorWorklet (AudioWorkletProcessor, 128-sample chunks)
    ↓ SharedArrayBuffer ring buffer
    ↓ WASM DSP kernel (optional Opus encoding)
    ↓ Socket.IO WebSocket (binary) or WebTransport datagrams
    ↓ Server relay → all receivers
```

### Android Receiver

```
UDP socket 0.0.0.0:41234  OR  TCP listener 0.0.0.0:41234+
    ↓ UDP recv thread  (SCHED_FIFO priority 1, 4 MB SO_RCVBUF)
    ↓ DuplicateFilter  (16×u32 bitmap, 512-packet window)
    ↓ XChaCha20Poly1305 decrypt  (optional)
    ↓ PacketJitterBuffer  (Mutex<BTreeMap<u64, JitterPacket>>, playout timing)
    ↓ Decoder thread  (~1 ms sleep polling):
        Opus   → opus_decoder.decode_float()
        FLAC   → Symphonia decode
        PCM    → direct f64 conversion
    ↓ AudioRingBuffer  (crossbeam ArrayQueue<Vec<f64>>, 16 384-chunk capacity)
    ↓ Oboe AudioOutputStream callback  (AAudio, LowLatency, Exclusive, f32 stereo):
        ASRC      → rubato sinc PLL (rate mismatch + drift)
        DspEngine → volume ramp, 10-band IIR EQ / FIR phase-linear EQ,
                    binaural spatializer, LUFS normalizer, soft limiter,
                    TPDF dither, 32-band spectrum analyzer
    ↓ AAudio hardware output  (device native rate, Exclusive sharing mode)
```

---

## Network Pipeline

### Transport options

| Transport | Port | Direction | Use case |
|---|---|---|---|
| UDP | 41234 | PC→Android | Primary low-latency path |
| TCP | 41234+ | PC→Android | Fallback (congested networks) |
| WebSocket | 3000 /ws | Browser→Server→Browser | Browser-to-browser |
| WebTransport (QUIC) | 4433 | Browser→Server→Browser | Low-latency browser path |
| RTCP NACK | 41235 | Android→PC | Packet retransmission requests |
| UDP multicast/broadcast | 41234 | Server→all | Server-side relay |

### Clock Sync (NTP-style)

```
Receiver sends:  PING [T1]
Sender replies:  PONG [T1, T2, T3]
Receiver reads:  T4
clock_offset = ((T2 - T1) + (T3 - T4)) / 2
```

---

## Thread Architecture

### Desktop Broadcaster (`hifi-streamer-desktop`)

| Thread | Priority | Purpose |
|---|---|---|
| WASAPI capture | TIME_CRITICAL (Win) / SCHED_FIFO 63 (mac) | CPAL audio callback |
| Network send | Default | Drains crossbeam_channel, sends UDP/TCP |
| UDP NTP server | Default | Responds to PING with PONG |
| RTCP NACK listener | Default | Receives NACKs, retransmits from PacketCache |
| Listener poller | Default | Polls signaling server for new Android IPs |
| Broadcast beacon | Default | Sends "HIFI_BROADCASTER" UDP broadcast every 1 s |

### Android Receiver (`rust-core`)

| Thread | Priority | Purpose |
|---|---|---|
| Oboe audio callback | SCHED_FIFO (Oboe-managed) | DSP + ASRC → hardware |
| UDP receive + TCP accept | SCHED_FIFO priority 1 | Receive all network data |
| UDP sub-thread | Default | Receive audio UDP packets |
| Decoder | Default | JitterBuffer → decode → AudioRingBuffer |
| Keep-alive | Default | HTTP /api/register_receiver every 30 s |

### Server (`hifi-server`)

| Thread | Priority | Purpose |
|---|---|---|
| Tokio runtime | Default | WS signaling, HTTP, WebTransport |
| UDP relay | TIME_CRITICAL (Win) / SCHED_FIFO 99 (Linux) | Relay UDP packets to native listeners |
| WASAPI loopback | TIME_CRITICAL (Win) | Capture + send to native listeners |

---

## Synchronization

- **Sample-level drift correction**: Kalman filter + PI controller in `pop_stereo()`. Buffer fullness error → PPM correction → ASRC `set_ppm_offset()`.
- **Adaptive jitter buffer**: `record_network_delay()` runs EMA + variance tracking. Target = mean + 3σ (NetEQ-style), clamped per format (Opus: 5–30 ms, FLAC: 20–150 ms).
- **Pre-buffer gate**: First playback deferred until `buffered_frames >= target_frames`. Old backlog trimmed on first pop.
- **Clock offset**: Stored in `AudioRingBuffer::clock_offset_us` (AtomicI64). Updated by NTP PING/PONG, used by `PacketJitterBuffer` for playout scheduling.

---

## Security

| Mechanism | Implementation |
|---|---|
| Per-packet encryption | XChaCha20Poly1305 AEAD. Nonce = seq‖key_prefix (24 bytes). |
| Key exchange | X25519 ECDH ephemeral + HKDF-SHA256 (PSK as HKDF salt). |
| Authentication | Room PIN + bearer token, `subtle::ConstantTimeEq`. |
| Rate limiting | `governor` crate. Per-IP: 100/s + burst 200. Per-PIN: 5 per 12 s. |
| Origin enforcement | WebSocket allows list: localhost, Tauri, hifi-audio.app. |
| XFF trust | Only from loopback peers (reverse-proxy guard). |

---

## Build and Deployment

- **Server**: Docker + docker-compose. Caddy TLS reverse proxy.
- **Desktop**: Tauri v2 build. `tauri.conf.json`.
- **Android**: Gradle + `build_rust_android.ps1` (cargo cross for arm64-v8a, armeabi-v7a).
- **Browser**: Vite + TypeScript. WASM via wasm-pack.
- **WASM SIMD**: Three bundles (scalar / SIMD / Relaxed-SIMD). Runtime probe via `WebAssembly.validate()`.

---

## Preliminary Weaknesses (Phase 1 will expand these)

1. **`get_time_us()` is process-local** — `START_TIME: LazyLock<Instant>` has no wall-clock relationship. PING/PONG compensates but only partially; long-term drift accumulates.
2. **All audio stored as `f64`** — `AudioRingBuffer` holds `Vec<f64>` (128 bytes/stereo frame). On ARM (Oboe f32 output) this doubles memory traffic vs f32.
3. **`PacketJitterBuffer` behind `Mutex<BTreeMap>`** — Locked by both UDP recv and decoder threads. BTreeMap insertion allocates. This is a jitter source.
4. **Decoder thread polls with `sleep(1 ms)`** — Active polling wastes CPU; should be condvar/channel wakeup.
5. **FLAC decode allocates per packet** — `decode_float()` creates `input.to_vec()` on every call. Symphonia `MediaSourceStream` wraps a heap copy.
6. **RTCP NACK retransmission is O(n)** — `PacketCache` linear scan over 2048 slots for each requested seq. Should index by `seq % 2048` directly.
7. **CPAL callback heap-allocates** — `crossbeam_channel::send((seq, Vec<u8>))` in the real-time callback. Vec allocation in audio callback causes non-deterministic latency.
8. **No RS FEC decoder** — `fec.rs` encodes only. Receiver has no Reed-Solomon reconstruction. XOR redundancy in Opus packets is not RS FEC.
9. **NACK port hardcoded to 41235** — No negotiation. Silently broken if port is blocked.
10. **`usesCleartextTraffic="true"` in manifest** — Intentional for LAN but not scoped.
11. **`tracing::error!` for informational WASAPI events** — Incorrect log level.
12. **ASRC mode vs EQ mode conflation** — Android `lib.rs` comments admit the mapping is wrong.
13. **Scratch files committed** — `scratch_lib.rs` (40 KB), `scratch2.txt` in `hifi-streamer-desktop/`.
14. **Manual Socket.IO framing** — `42["event",{}]` constructed by string format. Brittle.
15. **`flexaudio = "*"` wildcard** — Unpinned external dependency; any breaking release breaks the build silently.

---

## Unknowns Requiring Phase 1+ Investigation

1. What is `flexaudio`? Is it the same codebase published as a crate?
2. Full browser receiver decode path (`main-receiver.ts` 163 KB, unread).
3. WASM DSP kernel internals — what functions, what SIMD targets?
4. Full signaling state machine (only 200/1315 lines of `signaling.rs` read).
5. Whether WASAPI loopback via CPAL actually bypasses the Windows audio mixer.
6. Audio worklet ring buffer management (`PCMExtractorWorklet.ts`).
7. `hifi-core/examples/` and workspace `tests/` — unread.
8. Actual end-to-end latency measurements — no benchmarks found.
9. How WebSocket audio relay works (`relay.rs` is 568 bytes — suspiciously small).
10. Whether the ASRC + Kalman PLL produce audible artifacts under typical drift conditions.

---

## Summary

This is a **genuinely sophisticated real-time audio system** with:
- Real investment in low-latency: Oboe AAudio Exclusive, WASAPI loopback, DSCP EF, SCHED_FIFO
- Professional DSP: 10-band IIR biquad EQ + FIR phase-linear EQ, LUFS normalizer, binaural spatializer, soft limiter, TPDF dithering
- Good cryptography: XChaCha20Poly1305 AEAD + X25519 ECDH + HKDF-SHA256
- Multiple transport paths: UDP, TCP, WebSocket, WebTransport/QUIC
- Adaptive jitter buffering with Kalman filter
- High-quality ASRC: rubato sinc interpolation

The codebase shows signs of fast iterative development. Several architectural tensions exist in the real-time audio path, synchronization design, and network reliability layer. These will be fully catalogued in Phase 1.

---

*Phase 0 complete.*
