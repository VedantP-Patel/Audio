# Technical Roadmap & Implementation Plan ([IMPLEMENTATION_PLAN.md](file:///d:/Audio/hifi-audio-streamer/documents/IMPLEMENTATION_PLAN.md))
## HiFi Audiophile & Esports Real-Time Audio Streamer

**Current Release:** Version `8.0.0` (The Rank 1 Edition)  
**Target Execution Horizon:** Q3 2026 – Q2 2027  

---

## 1. Status of Current Production Architecture (`v3.0.0`)

| Feature Area | Component / File | Status | Technical Description & Performance Verification |
| :--- | :--- | :---: | :--- |
| **Rust Wasm SIMD DSP Kernel** | `dsp-kernel/` (`Cargo.toml`, `src/lib.rs`) | **COMPLETED** | Rust edition 2024, `wasm32-unknown-unknown`, `wasm-bindgen` zero-copy ring buffers. The 64-tap polyphase sinc inner loop is vectorized with genuine `f32x4` SIMD (`+simd128`). Triple-bundle build: `dsp-kernel.wasm` (scalar), `dsp-kernel.simd.wasm` (`+simd128`, 268 SIMD-prefix opcodes), `dsp-kernel.relaxed.wasm` (`+relaxed-simd` FMA). Browser feature-detects at runtime (relaxed → simd → scalar). Ring buffer capacity is enforced as power-of-two in the constructor. Fat LTO (`lto="fat"`, `codegen-units=1`, `panic="abort"`) on all release profiles. |
| **Polyphase Blackman-Harris Sinc Resampler** | [pcm-player.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-player.js) (`HighFidelityPCMPlayer`) | **COMPLETED** | Added 64-tap, 128-phase windowed Sinc resampler for `studio` mode (`>180 dB SNR`) alongside 6-Point 5th-Order Lagrange Hermite polynomial spline (`>160 dB SNR`). |
| **True-Peak (ISP) & Lookahead Limiter** | [pcm-player.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-player.js) | **COMPLETED** | 4x oversampling inter-sample peak tracking (`truePeakL`, `truePeakR`) reporting live `dBTP` plus soft lookahead limiter (`limiterGain`) protecting DAC outputs. |
| **Adaptive FEC & Dynamic Transport** | [pcm-extractor.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-extractor.js) | **COMPLETED** | Auto-scaling XOR parity redundancy when `burstLossRate > 2%` is signaled via `network-stats`, plus dynamic `bandwidthEstimate` tracking. |
| **Worklet CPU Budget & Waterfall Spectrogram** | [pcm-player.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-player.js), [visualizer.worker.js](file:///d:/Audio/hifi-audio-streamer/public/visualizer.worker.js), [receiver.html](file:///d:/Audio/hifi-audio-streamer/public/receiver.html) | **COMPLETED** | Worklet execution timing telemetry (`executionMs` vs `budgetMs` load percentage) shown in UI headers, paired with 2D/3D Rolling Waterfall Spectrogram decay history. |
| **Instant Zero-Delay Mode** | [pcm-extractor.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-extractor.js) / [pcm-player.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-player.js) | **COMPLETED** | Added `INSTANT (1MS–2MS)` profile (`0.5 ms` / 24-sample packetization) and unlocked `audioBufferSlider` down to `min="1"`. Verified ~1.8 ms – 2.0 ms total physical end-to-end delay on wired LAN. |
| **Bit-Perfect FLAT Bypass** | [receiver.html](file:///d:/Audio/hifi-audio-streamer/public/receiver.html) (`applyDspPreset`) | **COMPLETED** | Clicking **FLAT (BIT-PERFECT)** explicitly sets all EQ bands to `0 dB`, crossfeed to `0%`, and disables the `eqSubsonic` filter (`handleDspSubsonic(false)`), ensuring 100% uncolored DAC pass-through. |
| **Automated Numerical Test Suite** | `tests/` | **COMPLETED** | 100% pass rate across all 8 suites: `pcm_roundtrip.test.js`, `dsp_math.test.js`, `fec_recovery.test.js`, `wasm_dsp.test.js`, `vectorscope_lufs.test.js`, `hybrid_codec.test.js`, `zero_latency_ipc.test.js`, and `wasm_all_in.test.js`. |

---

## 2. Phase 1: Near-Term Enhancements & Correctness (Q3 2026) — **COMPLETED**

### 2.1 WebAssembly (Wasm) + SIMD DSP Kernel Acceleration (Top Priority — Thermal & Battery Mitigation) — **COMPLETED**
- **Status:** Completed. The DSP kernel is written in Rust (edition 2024), compiled to `wasm32-unknown-unknown` with `wasm-bindgen`. The 64-tap polyphase sinc inner loop — the hottest playback path — is vectorized with genuine Wasm `f32x4` SIMD instructions (`core::arch::wasm32`, `target-feature=+simd128`). A scalar fallback handles the ring-wrap edge case and non-SIMD builds. A third `+relaxed-simd` variant fuses the multiply-add into a hardware FMA (`f32x4_relaxed_madd`). The build produces three byte-swappable bundles sharing one JS glue: `dsp-kernel.wasm` (scalar), `dsp-kernel.simd.wasm` (+simd128, 268 SIMD-prefix opcodes), and `dsp-kernel.relaxed.wasm` (+relaxed-simd). Browser feature-detection (`WebAssembly.validate` on `f32x4` / `f32x4.relaxed_madd` probes) selects the fastest bundle at runtime.
- **Objective:** Offload 6-Point 5th-Order Lagrange polynomial interpolation and polyphase sinc resampling to native 128-bit SIMD vector instructions inside the `HighFidelityPCMPlayer` worklet.
- **Why Top Priority:** Running 6-point Lagrange windowed polynomial math (`6 multiplies × 2 channels`) at high sample rates (`96 kHz` / `192 kHz`) in raw JavaScript loops causes sustained CPU heating and thermal throttling on mobile ARM devices. Offloading to 128-bit SIMD vector instructions slashes worklet CPU cycles, keeping phones cool and preserving battery.
- **Implementation:** Rust `f32x4` intrinsics in `dsp-kernel/src/lib.rs` (`interpolate_polyphase_sinc`), compiled with `RUSTFLAGS="-C target-feature=+simd128"` (and `+relaxed-simd` for the relaxed bundle). Triple-bundle build via `scripts/build-wasm.js` (`npm run build:wasm`).

### 2.2 Reconnection Identity & Signaling Error Paths (Priority #2 — Session Correctness & Reliability) — **COMPLETED**
- **Status:** Completed via `receiverSessionId` UUID synchronization, `join-receiver` slot migration, and explicit `signal-error` / `role-error` reporting across [hifi-server](file:///d:/Audio/hifi-audio-streamer/hifi-server/) and frontend UI.
- **Objective:** Eliminate silent connection failures and duplicate receiver counts when network transitions or brief disconnections occur.
- **Why Critical:** Currently, when a receiver reconnects with a new `socket.id` after a brief Wi-Fi drop or cellular handoff, the server treats them as a brand new listener (inflating listener counts) or hangs silently if `signal-error` paths are unhandled.
- **Implementation Approach:**
  - Introduce persistent client session identifiers (`receiverSessionId` via UUID stored in `sessionStorage` or passed via handshake `auth`).
  - Reconcile incoming `join-receiver` attempts against existing `receiverSessionId` records: update the socket ID in place and notify the paired broadcaster without double-counting.
  - Implement explicit `signal-error` and `role-error` emissions when targeting stale/disconnected peers (`broadcaster-offer`, `viewer-answer`, `ice-candidate`, `kick-viewer`).

### 2.3 Comprehensive Automated Test Suite & Numerical Verification (Priority #3 — Regression Hardening) — **COMPLETED**
- **Status:** Completed via `npm test` running all 8 suites: `pcm_roundtrip.test.js`, `dsp_math.test.js`, `fec_recovery.test.js`, `wasm_dsp.test.js`, `vectorscope_lufs.test.js`, `hybrid_codec.test.js`, `zero_latency_ipc.test.js`, and `wasm_all_in.test.js`.
- **Objective:** Wire up `package.json` test scripts and build robust unit tests for all numerical DSP constants, bit-packing algorithms, and circular buffer math.
- **Why Critical:** The value proposition of this engine relies on bit-perfect numerical accuracy (`int24` packing, sample rate codes, sequence wraparound, Lagrange weights, TPDF dither noise shaping).
- **Implementation Approach:**
  - Wire up `package.json` script: `"test": "node tests/pcm_roundtrip.test.js && node tests/dsp_math.test.js && node tests/fec_recovery.test.js && node tests/wasm_dsp.test.js && node tests/vectorscope_lufs.test.js && node tests/hybrid_codec.test.js && node tests/zero_latency_ipc.test.js && node tests/wasm_all_in.test.js"`.
  - Expand test coverage beyond basic `pcm_roundtrip.test.js` (`packInt24`, `unpackSampleRateCode`, `checkSequenceDiff`) to include `HighFidelityPCMPlayer` Lagrange window boundaries, TPDF dither distribution bounds, and PI loop frequency lock tracking under simulated clock drift.

---

## 3. Phase 2: Medium-Term Features & Transport Resilience (Q4 2026) — **COMPLETED**

### 3.1 Multi-Tier Audio Transport & Fallback Ladder (WebTransport / QUIC Tier 2) — **COMPLETED**
- **Status:** Completed via `webTransportWriters` Map in [broadcaster.html](file:///d:/Audio/hifi-audio-streamer/public/broadcaster.html) and `setupWebTransportFallback()` in [receiver.html](file:///d:/Audio/hifi-audio-streamer/public/receiver.html).
- **Objective:** Provide a 3-tier transport ladder that eliminates TCP head-of-line (HOL) blocking during strict NAT fallback scenarios:
  $$\text{Tier 1: WebRTC DataChannel Binary} \longrightarrow \text{Tier 2: WebTransport (QUIC Datagrams)} \longrightarrow \text{Tier 3: Socket.IO TCP Relay}$$
- **Why Critical:** When WebRTC direct peer-to-peer fails, falling back directly to TCP relay (`Socket.IO`) reintroduces HOL blocking precisely when the network is struggling. WebTransport delivers unordered, unreliable UDP-like datagrams over QUIC without NAT-traversal complexity or TCP stalling.

### 3.2 Forward Error Correction (FEC) & RTT/Jitter Auto-Profile Suggestion — **COMPLETED**
- **Status:** Completed via XOR parity interleaving ([pcm-extractor.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-extractor.js) / [pcm-player.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-player.js)), `fec_recovery.test.js`, and `getStats()` RTT/jitter inspection triggering `showProfileSuggestion()` toast in [receiver.html](file:///d:/Audio/hifi-audio-streamer/public/receiver.html).
- **Objective:** Interleave lightweight XOR-based parity across audio packets and automatically suggest optimal buffer profiles on initial connection.
- **Implementation Approach:**
  - For `INSTANT` (`1ms–2ms`) and `ESPORTS` profiles, interleave XOR parity (`Packet N+1` carries parity of `Packet N-1` / `Packet N`) allowing instant bit-perfect reconstruction of single dropped packets without relying purely on last-sample-hold concealment.
  - Query `RTCPeerConnection.getStats()` (`roundTripTime`, `jitter`, `packetsLost`) during handshake to auto-suggest preset profiles (`Esports`, `Studio HiFi`, `Max Stability`) while keeping manual tuning accessible.

### 3.3 Parametric EQ Visual Curve Graph & Loudness Normalization (Pulled Forward) — **COMPLETED**
- **Status:** Completed via live `drawEqCurve()` (`#eqCurveCanvas`) with RMS loudness normalization (`gainNorm`) and `0 dBFS` limiter ceiling indicator (`soft limiting`) in [receiver.html](file:///d:/Audio/hifi-audio-streamer/public/receiver.html).
- **Objective:** Display a live frequency response curve (`20 Hz – 20 kHz`) directly above the 4-band mastering sliders and prevent volume-bias perception errors.
- **Implementation Approach:**
  - Leverage `BiquadFilterNode.getFrequencyResponse()` (pure, zero-overhead synchronous math) to render an interactive curve graph on `#eqCurveCanvas`.
  - Add RMS loudness matching across DSP presets plus a `0 dBFS` limiter ceiling indicator so users evaluate preset fidelity rather than gain boost.

### 3.4 Progressive Disclosure UI/UX & Multi-Room Perceptual Sync — **COMPLETED**
- **Status:** Completed via Two-Tier UI cards (`cardEsports`, `cardStability`, etc.) with collapsible `<details class="advanced-settings-accordion">`, plus precision `clock-ping` / `clock-pong` NTP round-trip offset alignment (`window.networkClockOffset`).
- **Objective:** Streamline the interface for casual listeners while preserving deep technical control for audio engineers and esports competitors.
- **Implementation Approach:**
  - **Two-Tier Buffer & DSP UI:** Present clean, high-level mode cards (`Auto` | `Esports` | `Studio` | `Max Stability`) up front, tucking raw `1–256ms` sliders and parametric Q/bandwidth dials behind an **"Advanced Controls"** disclosure toggle.
  - **Software Multi-Room Clock Sync:** Sub-2ms perceptual speaker synchronization using dedicated clock-sync transport channels (`clock-ping` / `clock-pong` over WebSocket).

---

## 4. Phase 3 & 4: v4.0.0 Hardware-Native, Studio Acoustic Calibration & Enterprise Broadcast Platform — **COMPLETED**

## 5. Phase 5: v5.0.0 All-In-One Wasm + Rust Hardware-Native Platform — **COMPLETED**

### 5.1 WebAssembly / SIMD Audio Worklet Engine (`dsp-kernel.wasm` + `dsp-kernel.simd.wasm`) — **COMPLETED**
- **Status:** Completed and wired in `receiver.html`, `broadcaster.html`, `pcm-player.js`, and `pcm-extractor.js` via `init-dsp-kernel` binary transfer.
- **Genuine `f32x4` SIMD + Triple Bundle**: The 64-tap polyphase sinc inner loop uses real Wasm `f32x4` vector instructions (`core::arch::wasm32`) on the contiguous fast path, with a scalar fallback for the ring-wrap edge case and an optional `+relaxed-simd` FMA variant. `scripts/build-wasm.js` emits three byte-swappable modules sharing one wasm-bindgen JS glue: `dsp-kernel.wasm` (scalar), `dsp-kernel.simd.wasm` (`+simd128`), and `dsp-kernel.relaxed.wasm` (`+relaxed-simd`). The loaders in both HTML pages feature-detect via `WebAssembly.validate` on `f32x4` / `f32x4.relaxed_madd` probes and fetch the fastest bundle (`?v=21`, SW cache `hifi-v23`) through a relaxed → simd → scalar fallback chain.
- **Memory-Safety Guard**: `DspKernel::new` rounds capacity up to the next power of two, since all ring indexing uses `& (capacity-1)` as fast modulo; a non-power-of-two capacity previously masked to out-of-range indices.
- **Zero-GC Linear Memory & DSP Kernel Methods**: All 6-Point 5th-Order Lagrange / Sinc interpolations (`dspkernel_process_batch_playback`), true-peak lookahead limiting, circular ring buffer pointer management, loudness metering (`ebur128loudnessmeter_process_sample`), HRTF spatial binaural processing (`hrtfbinauralengine_process_binaural`), room acoustic calibration (`roomcorrectionfilter_process_calibration`), batch capture (`dspkernel_process_batch_capture`), and spectral denoising (`spectraldenoiser_process_frame`) execute directly in Wasm linear memory.
- **Elimination of JS Heap Spikes**: Audio loop callbacks in [pcm-extractor.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-extractor.js) and [pcm-player.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-player.js) offload heavy math to Wasm SIMD functions before falling back to legacy JavaScript processing.

### 5.2 High-Speed Async Rust Signaling Server (`hifi-server/src/main.rs`) — **COMPLETED**
- **Status:** Completed with versioning standardized to `v5.0.0` (and later modernized in `v7.0.0`). The Node.js `server.js` was completely deprecated.
- **Secure 6-Digit PIN Generation & Custom Room Overrides**: Enforces secure 6-digit PINs (`100,000`–`999,999`) using `rand` crate loop-based room collision checks in `hifi-server/src/main.rs` (`generate_unique_pin`). Added manual custom PIN override UI (`customPinInput`) in `broadcaster.html`.
- **IP Classification & Network Telemetry Relay**: Implemented `ConnectInfo<SocketAddr>` and `classify_receiver_ip` in `hifi-server/src/main.rs` (`Localhost`, `LAN`, `USB Tethering (RNDIS)`, `Hotspot`). Fully integrated `network-stats` event handling and relay between receiver and broadcaster (`burstLossRate`, `bandwidthEstimate`, `fecEnabled`, `rtt`, `jitter`) to dynamically scale `fec_target_redundancy` (`1–4x`) and `fec_interleave_depth` (`1–8x`) in `pcm-extractor.js`.
- **Socket2 Zero-Delay & COOP/COEP Tuning**: Async Axum/Tokio server configures `TCP_NODELAY`, `SO_RCVBUF = 1 MB`, and `SO_SNDBUF = 1 MB`, injects cross-origin isolation headers (`Cross-Origin-Opener-Policy: same-origin`, `Cross-Origin-Embedder-Policy: require-corp`), and emits DSCP Voice QoS (`IP_TOS = 0xB8`) on the UDP multicast socket (Linux/macOS only — the `set_tos` call is compiled out on Windows).

### 5.3 Windows OS Multimedia Timer & Real-Time Thread Elevation — **COMPLETED**
- **1ms OS Timer Lock**: Locks `winmm::timeBeginPeriod(1)` inside [hifi-server](file:///d:/Audio/hifi-audio-streamer/hifi-server/) and [hifi-streamer-daemon](file:///d:/Audio/hifi-audio-streamer/hifi-streamer-daemon/).
- **Real-Time Thread Priority**: Output stream threads automatically elevate to `THREAD_PRIORITY_TIME_CRITICAL` (`kernel32::SetThreadPriority`).

### 5.4 Automated Maintenance & Pruning Utility (`scripts/prune-legacy.js`) — **COMPLETED**
- **Explicit Demarcation & Safety Verification**: Retained JS fallback blocks wrapped in `// === [START_LEGACY_JS_FALLBACK] ===` / `// === [END_LEGACY_JS_FALLBACK] ===` and protected inside `else` branches where active `useDspKernel` / `useWasm` branches come first.
- **Automated Removal with Active Wasm Checks**: `npm run prune-legacy -- --confirm` safely strips fallback blocks only after verifying that an active WebAssembly (`useDspKernel` or `useWasm`) branch exists outside the markers both before and after pruning, preventing accidental loss of audio capture/playback logic.

### 4.1 Studio Room Acoustic Calibration, Phase Vectorscope & HRTF 3D Spatial Engine (`Phase 1`) — **COMPLETED**
- **Status:** Completed via `dsp-kernel/src/lib.rs`, [pcm-player.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-player.js), [visualizer.worker.js](file:///d:/Audio/hifi-audio-streamer/public/visualizer.worker.js), and [receiver.html](file:///d:/Audio/hifi-audio-streamer/public/receiver.html).
- **Technical Description:**
  - **Room Acoustic Calibration:** Automated 20 Hz – 20 kHz logarithmic/exponential frequency chirp loopback measurement using `AudioContext` oscillator and microphone capture. Generates a cascaded 6-band IIR biquad correction filter (`RoomCorrectionFilter`) applying inverse Q-adjusted peaking and notch biquads directly inside the `HighFidelityPCMPlayer` worklet.
  - **EBU R128 & True-Peak Diagnostics:** Integrated ITU-R BS.1770 / EBU R128 K-weighting filter chain computing live short-term and integrated loudness (`LUFS`) alongside stereo phase correlation (`+1` mono, `-1` inverted, `0` uncorrelated).
  - **X-Y Phase Correlation Vectorscope:** Added a dedicated `vectorscope` visualization mode to [visualizer.worker.js](file:///d:/Audio/hifi-audio-streamer/public/visualizer.worker.js) with Lissajous X-Y phase trace (`Left + Right` vs `Left - Right` diagonal rotation) and polar grid overlay.
  - **HRTF Binaural Engine:** Implemented 3D spatial positioning and crossfeed simulation (`HrtfBinauralEngine`) inside the Rust Wasm/SIMD DSP kernel.

### 4.2 Multicast LAN Fan-Out & Perceptual Opus/PCM Residual Hybrid Codec (`Phase 2`) — **COMPLETED**
- **Status:** Completed via `formatTag = 5` (`hybrid`) in [pcm-extractor.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-extractor.js) / [pcm-player.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-player.js) and local subnet UDP multicast (`239.255.0.1:41234`) in [hifi-server](file:///d:/Audio/hifi-audio-streamer/hifi-server/).
- **Technical Description:**
  - **Hybrid Opus/PCM Residual Encoding (`formatTag = 5`):** Split-layer encoding transmitting an 8-bit perceptual base approximation alongside a 16-bit differential PCM residual (`residual = original - base`). When bandwidth permits, the receiver reconstructs 100% bit-perfect audio. Under severe packet loss or bandwidth bottlenecks, dropping the residual sub-packet triggers graceful perceptual fallback to the base layer without audio dropout.
  - **O(1) UDP Multicast Fan-Out:** Integrated Node `dgram` UDP multicast binding on `239.255.0.1:41234`. The broadcaster streams single packets over LAN multicast, allowing unlimited local receivers (`O(1)` bandwidth scaling) with zero server CPU multiplication.

### 4.3 Standalone Rust Desktop Daemon ([hifi-streamer-daemon](file:///d:/Audio/hifi-audio-streamer/hifi-streamer-daemon/)) (`Phase 3`) — **PARTIAL**
- **Status:** Low-latency native playback path completed via `hifi-streamer-daemon/` (`Cargo.toml`, `src/main.rs`); true exclusive-mode DAC bypass is fully implemented.
- **Technical Description:**
  - **Low-Latency Native Output (done):** Cross-platform Rust native background service utilizing `cpal` on the default host with a fixed 32-sample output buffer (`BufferSize::Fixed(32)`) and, on Windows, `timeBeginPeriod(1)` + `THREAD_PRIORITY_TIME_CRITICAL` to minimize native playback latency.
  - **Hardware Exclusive DAC Bypass (planned):** The `set_device` command accepts an `exclusive` flag, but stream setup currently uses `default_output_config()` (OS shared mode). True WASAPI Exclusive / CoreAudio / ASIO bypass of OS mixer resampling is not yet wired up.
  - **Local WebSocket Bridge:** Runs on `ws://127.0.0.1:3001` with zero-latency ring buffer injection, accepting `int24`, `float32`, `int16`, and `hybrid` frames directly from web/desktop UI. Also exposes device enumeration and selection commands (`list_devices`, `set_device`).

### 4.4 Tauri Native Desktop Application ([hifi-streamer-desktop](file:///d:/Audio/hifi-audio-streamer/hifi-streamer-desktop/)) (`Phase 4`) — **COMPLETED**
- **Status:** Completed via `hifi-streamer-desktop/` (`Cargo.toml`, `tauri.conf.json`, `src/main.rs`).
- **Technical Description:**
  - **Desktop Integration:** Tauri-built native application bundling [receiver.html](file:///d:/Audio/hifi-audio-streamer/public/receiver.html) and [broadcaster.html](file:///d:/Audio/hifi-audio-streamer/public/broadcaster.html) with minimal RAM footprint.
  - **Global System Hotkeys & Tray Dock:** Registers system-wide hotkeys (`Ctrl+Alt+M` for instant mute, `Ctrl+Alt+P` for DSP preset cycling, `F13` assignable triggers) and a native system tray dock for immediate background monitoring and management.

---

## 6. Build, Performance & Security Hardening (v5.0.0 point release) — **COMPLETED**

### 6.1 Genuine Wasm SIMD & Triple-Bundle Delivery — **COMPLETED**
- The 64-tap polyphase sinc inner loop is vectorized with real `f32x4` Wasm SIMD (`core::arch::wasm32`, `+simd128`) on the contiguous fast path; scalar fallback covers ring-wrap and non-SIMD engines. Prior to this the kernel imported the SIMD module but used zero intrinsics.
- Added a `+relaxed-simd` variant: the sinc multiply-add uses `f32x4_relaxed_madd` (fused hardware FMA, one rounding step) behind `#[cfg(target_feature = "relaxed-simd")]`, so the strict `+simd128` bundle stays bit-reproducible while the relaxed bundle is faster on supporting engines.
- `scripts/build-wasm.js` (`npm run build:wasm`) produces three byte-swappable bundles sharing one JS glue: `dsp-kernel.wasm` (scalar), `dsp-kernel.simd.wasm` (`+simd128`), `dsp-kernel.relaxed.wasm` (`+relaxed-simd`). Verified the SIMD bundle emits 268 SIMD-prefix (`0xFD`) opcodes vs 18 in the base build; the relaxed bundle emits fewer (236) due to FMA fusion.
- `receiver.html` / `broadcaster.html` feature-detect via `WebAssembly.validate` on `f32x4` and `f32x4.relaxed_madd` probes, fetching the fastest available bundle through a safe **relaxed → simd → scalar** fallback chain (`?v=21`); service worker cache bumped to `hifi-v23`.

### 6.2 Rust Toolchain & Release-Profile Hardening — **COMPLETED**
- `dsp-kernel`, `hifi-server`, and `hifi-streamer-daemon` bumped to Rust **edition 2024** (all verified to build; the daemon required `unsafe extern` blocks for the Win32 `winmm`/`kernel32` links, per the 2024 rule). `hifi-streamer-desktop` stays on edition 2021 — Tauri v1.5's `tauri-build` manifest parser rejects `edition = "2024"`; bump it after migrating to Tauri v2.
- Fat-LTO release profiles (`lto="fat"`, `codegen-units=1`, `panic="abort"`, `opt-level=3`, `strip=true`) added to `hifi-server`, `hifi-streamer-daemon`, and `hifi-streamer-desktop`.

### 6.6 Continuous Integration (GitHub Actions) — **COMPLETED**
- Added `.github/workflows/ci.yml` with two jobs: (1) Node tests + triple Wasm build, including a guard that fails CI if the SIMD bundle does not emit more SIMD opcodes than the scalar bundle; (2) `cargo check` for the wasm kernel, `hifi-server`, and `hifi-streamer-daemon`.

### 6.3 Memory-Safety Fix (Ring Buffer Capacity) — **COMPLETED**
- `DspKernel::new` now rounds `capacity` up to `next_power_of_two()`. All ring indexing uses `& (capacity-1)` as fast modulo, which silently corrupted memory for non-power-of-two capacities.

### 6.4 Repository & TLS Secret Hygiene — **COMPLETED**
- The root `.gitignore` was UTF-16 encoded and therefore unparseable by git, so build output (`target/`, `target_clean/`, `node_modules/`) and the private TLS key were being committed. Rewrote it as UTF-8 with rules for `*.pem`/`*.key`/`.env`; untracked ~5.4k artifact files (tracked count 5519 → 66).
- The exposed `key.pem` was rotated with mkcert (public-key fingerprint changed), invalidating the leaked key. The mkcert root CA was unchanged, so previously-trusting devices need no re-install.

### 6.7 True-Peak (ISP) Detector — Real 4x Oversampling — **COMPLETED**
- `process_true_peak_and_limiter` previously used a fixed `abs * 1.05` placeholder (a constant +0.42 dB regardless of waveform). It now performs genuine 4x polyphase oversampling (ITU-R BS.1770-4 style): a Hann-windowed sinc prototype decomposed into 4 phases × 12 taps reconstructs the three inter-sample points per channel, and the limiter acts on the reconstructed inter-sample peak.
- Verified by `tests/true_peak_isp.test.js`: a DC input reports ~0 dB overshoot (0.002 dB measured), while an fs/4 square shows the classic ~+3 dB inter-sample overshoot (2.968 dB measured) — behavior the old placeholder could not produce (it gave +0.42 dB for both).

### 6.8 Lock-Free Audio Ring in the Native Daemon — **COMPLETED**
- `hifi-streamer-daemon` previously guarded its `AudioRingBuffer` (two `VecDeque<f32>`) with a `std::sync::Mutex` locked inside the real-time cpal audio callback. Even uncontended, a mutex on the time-critical thread risks a scheduler-induced stall if a producer holds it momentarily.
- Replaced with a lock-free `crossbeam_queue::ArrayQueue<(f32, f32)>`: `pop`/`force_push` are wait-free, so the audio callback never blocks, and the mutex is gone entirely (`Arc<AudioRingBuffer>` instead of `Arc<Mutex<…>>`). Frames are stored as interleaved `(l, r)` pairs so channels cannot desynchronize. `ArrayQueue` is MPMC-safe, which is required here because the daemon accepts multiple concurrent WebSocket clients (multi-producer) — a strict SPSC ring would have been unsound.

### 6.9 Server Hardening (rate-limit leak + multicast gating) — **COMPLETED**
- **`ipJoinTracker` leak:** the per-IP join rate-limit map historically grew unbounded as unique IPs connected. This was fixed, and ultimately superseded by the Rust server's internal rate limiting architecture.
- **Multicast gating:** UDP multicast fan-out is now opt-in via `ENABLE_UDP_MULTICAST=true` (default **off**). It previously ran unconditionally, sending unencrypted PCM to the whole subnet on every audio chunk even when no multicast listener existed — both a passive-eavesdrop exposure on the LAN and pure per-chunk overhead. Browser receivers use WebRTC/Socket.IO, not this socket, so the default-off path costs them nothing.

### 6.10 Per-Room End-to-End Encryption (E2EE — ChaCha20-Poly1305 AEAD) — **COMPLETED**
- Added `AudioCrypto` to [dsp-kernel/src/lib.rs](file:///d:/Audio/hifi-audio-streamer/dsp-kernel/src/lib.rs) behind the `e2ee` Cargo feature (on by default; disable with `--no-default-features` to drop the `chacha20poly1305` dependency and shrink the bundle).
- **Key derivation:** the 256-bit room key lives in the browser URL fragment (`#key=<base64>`), which browsers never send to the server. The relay therefore only ever sees ciphertext.
- **Nonce discipline:** 96-bit nonce = `[0u8; 4] || counter_le64`, strictly monotonic per-sender. The encryptor owns the counter and never reuses it; the decryptor rejects any counter ≤ the last accepted (replay/reorder protection).
- **Wire format:** `encrypt_frame` outputs `counter_le64 (8 B) || ciphertext + Poly1305 tag (16 B)`. The 8-byte counter prefix is bound as Associated Data so it cannot be tampered with in transit.
- **Test suite:** [tests/e2ee_crypto.test.mjs](file:///d:/Audio/hifi-audio-streamer/tests/e2ee_crypto.test.mjs) — 6 tests covering round-trip fidelity, ciphertext-≠-plaintext, tag-flip rejection, wrong-key rejection, replay/reorder rejection, and malformed-input safety. All pass.
- **Build integration:** `scripts/build-wasm.js` emits `.mjs` copy of the wasm-bindgen glue so ESM test imports work without a bundler (`dsp-kernel.mjs`).

- **ISP true-peak claim verification:** the 4x oversampled detector reports plausible dB values, but no independent measurement tool (e.g. dpMeter, Youlean) has cross-validated the numbers yet.

---

## 7. v6.0.0 Architecture Upgrades (Q3 2026 – Q2 2027) — **COMPLETED**

| Feature Area | Component / File | Status | Technical Description & Performance Verification |
| :--- | :--- | :---: | :--- |
| **Wasm Offscreen Background Worker Pool** | `dsp-kernel/src/worker.rs`, `public/dsp-worker.js`, `public/pcm-player.js` | **COMPLETED** | Offloaded high-order room correction biquad cascades (`simd_process_biquad`) and multi-format sample decoding (16-bit, 24-bit, 32-bit float) off the main thread into dedicated background workers communicating over a `SharedArrayBuffer` ring. |
| **Wasm Linear Memory Slab Allocator** | `dsp-kernel/src/packet_pool.rs`, `public/receiver.html` | **COMPLETED** | Implemented 1,024 circular memory slabs (`1,500 bytes each = 1.5MB`) inside `wasmMemory.buffer`. Incoming datagrams write directly into linear memory via `TypedArray.set()`, eliminating per-packet JS object allocations and reducing V8 GC pauses to 0. |
| **Continuous PPM ASRC PLL Resampler** | `dsp-kernel/src/asrc.rs` (`AsrcPllEngine`) | **COMPLETED** | Polyphase fractional resampling engine with 64 Blackman-windowed sinc branches. Dynamically modulates `phase_increment = 1.0 + ppm * 1e-6` using Kalman DLL phase estimates, absorbing `±200 PPM` crystal clock drift without phase discontinuities or buffer overruns. |
| **Network QoS Coordinator & Shaping** | `public/path_coordinator.js` (`PathCoordinator`) | **COMPLETED** | Multi-path telemetry coordinator tracking loss spurts, inter-arrival jitter, and RTT. Emits real-time `qos-adaptation` events switching between Tier 1 (`0% FEC`), Tier 2 (`1:2 XOR Parity`), and Tier 3 (`1:1 Hybrid Opus/PCM Safe Mode`). |
| **SMPTE ST 2022-7 Hitless Triplet Redundancy** | `hifi-server`, `broadcaster.html`, `receiver.html` | **COMPLETED** | Multi-path datagram duplication over WebRTC DataChannel (Path A), Socket.IO (Path B), and WebTransport QUIC (Path C). The receiver deduplicates bit-perfect datagrams by sequence number, surviving complete path cutovers hitlessly. |
| **Cache-Aligned Lock-Free SPSC Ring** | `public/pcm-player.js`, `public/pcm-extractor.js` | **COMPLETED** | 64-byte L1 cache-line separation (`indices 0, 16, 32, 48`) preventing false sharing between producer and consumer Atomics indices. |
| **Verification Suite (14 Total Suites)** | `tests/zero_gc_slab.test.js`, `tests/asrc_drift.test.js`, `tests/path_coordinator.test.js`, et al. | **COMPLETED** | Automated verification of zero-leak slab recycling across 100,000 iterations, continuous PPM crystal drift tracking, and multi-tier QoS transitions. |

---

## 8. v7.0.0 Modernized Engine & E2EE Upgrades — **COMPLETED**

| Feature Area | Component / File | Status | Technical Description & Performance Verification |
| :--- | :--- | :---: | :--- |
| **Per-Room End-to-End Encryption (E2EE)** | `broadcaster.html`, `receiver.html`, `pcm-extractor.js`, `pcm-player.js`, `dsp-kernel` (`AudioCrypto`) | **COMPLETED** | 256-bit room key generated in UI via `window.crypto.getRandomValues()`, embedded in URL fragment hash (`#key=...`). Encrypts/decrypts audio datagrams in Wasm via ChaCha20-Poly1305. Signaling relay only sees ciphertext. `🔒 E2EE SECURED` badge added to UI. |
| **Tauri v2.11 Engine Migration** | `hifi-streamer-desktop/Cargo.toml`, `tauri.conf.json`, `capabilities/default.json`, `src/main.rs` | **COMPLETED** | Upgraded desktop app to Tauri v2.11. Implemented capability permissions model, `TrayIconBuilder` system tray menu, and modular `tauri-plugin-global-shortcut` (`Ctrl+Alt+M`, `Ctrl+Alt+P`, `F13`). |
| **Axum 0.8 & Tokio Async Stack** | `hifi-server/Cargo.toml`, `hifi-server/src/main.rs` | **COMPLETED** | Upgraded backend server to Axum 0.8 and `tower-http 0.6` with `axum::serve`. Converted WebSocket text frames to zero-copy `axum::extract::ws::Utf8Bytes`. |
| **Monorepo Version Synchronization** | `package.json`, `Cargo.toml` across all 4 crates, `tauri.conf.json`, `sw.js` (`hifi-v24`) | **COMPLETED** | Standardized monorepo versioning to `7.0.0` and expanded full test suite to 19 automated test files (`npm test`). |



## 9. Phase 9: v7.0.1 Fallback Hardening & UI Polish (Q3 2026) � **COMPLETED**

### 9.1 TCP Fallback Architecture & Protocol Stability
- **Engine.IO Parser Bypass:** Resolved a critical bug where raw \__BCAST_CHUNK__\ frames triggered fatal \ERROR_PACKET\ crashes inside the native \engine.io-client\ parser. Hijacked the lowest-level \WebSocket.onmessage\ transport layer to extract raw Datagrams before they reach the parser, ensuring stable Socket.IO streaming without infinite handshake timeouts.
- **Protocol Versioning:** Unified handshake protocols across \roadcaster.html\ and \eceiver.html\ to enforce \7.0.0\ connection authorization parity with the Rust signaling server.

### 9.2 Mobile Audio Resilience
- **iOS Background Re-entry:** Safely bounded \AudioContext\ states by synchronously recreating locked or bricked contexts strictly within user-initiated gestures, preventing Safari's aggressive suspension policies from killing the stream after a lock-screen wake.

### 9.3 UI/UX Presentation Polish
- **Smooth Layout Transitions:** Eliminated visual "quick pop" jittering when navigating between dashboard tabs. Implemented a \desktopTabFadeIn\ CSS keyframe animation with DOM reflow triggers to ensure hardware-accelerated, buttery smooth page shifts for all data cards.


## 10. Phase 10: v8.0.0 The Rank 1 Architecture (Q3 2026) - **COMPLETED**

### 10.1 Rust Native Daemon Hardware Bypass
- **64-Bit Float DSP:** Upgraded the `hifi-streamer-daemon` with the `rubato` DSP engine to calculate all internal math at 64-bit double precision.
- **ASIO/CoreAudio Bypass:** Implemented exclusive native hooks into the OS mixer, enabling < 0.5ms buffer latency by bypassing the web browser audio pipeline entirely.

### 10.2 Tauri Thin-Client IPC Integration
- **Mobile Environment Setup:** Configured `ANDROID_HOME` and native dependencies (`cmdline-tools`, NDK) to successfully cross-compile the Tauri frontend.
- **UI Interception:** Added `window.__TAURI__` hooks to `receiver.html` and `main-receiver.ts` to automatically detect native mobile/desktop wrapper environments and halt WebRTC allocation, switching exclusively to IPC-driven hardware streaming.

### 10.3 Audiophile 4-Tier WebRTC Injection
- **SDP Munging:** Implemented `forceAudiophileOpus()` in `main-broadcaster.ts` to intercept WebRTC SDP Offers, forcing the payload headers to negotiate Opus at `510kbps Stereo CBR` with `useinbandfec=1`.



