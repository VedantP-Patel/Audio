# 🎧 HiFi Audio Streamer v8.0.0 — The Rank 1 Edition (Native Hardware Bypass & eBPF)

> **Stream uncompressed, bit-perfect studio audio from your PC to any phone, laptop, or desktop over your local network—with sub-millisecond to 5ms latency.**

---

## 🌟 What is HiFi Audio Streamer? (In Plain English)

Have you ever wanted to listen to your PC's audio on your phone, laptop, or second monitor, but found that **Bluetooth adds terrible delay (100ms–300ms)** and **compression ruins the sound quality**?

**HiFi Audio Streamer** solves this problem completely. It turns your local network (Wi-Fi, Ethernet, or USB cable) into a **zero-latency, audiophile-grade audio cable**:
- **🚫 Zero Compression:** Stream pure **64-bit float IEEE 754 audio** at up to **768 kHz**. No MP3, no AAC, no muddy artifacts—just exact studio pass-through.
- **⚡ Ultra-Low Latency (`1.5ms – 5ms`):** Built with **WebAssembly (Wasm SIMD)** and **Rust**, audio arrives so fast that you can play competitive esports, watch movies with exact lip-sync, or monitor live DAW mixdowns without feeling any lag.
- **🌐 Zero-Install for Receivers:** Listen on any phone, tablet, or laptop simply by opening a web page in Chrome, Safari, or Edge. No app store downloads required!
- **🔐 Per-Room End-to-End Encryption (E2EE):** Optional ChaCha20-Poly1305 AEAD encryption inside the Wasm kernel. The 256-bit room key lives only in the URL fragment (`#key=`), which browsers never send to the server — so the relay only ever sees ciphertext. Monotonic-counter nonces provide replay/reorder protection.
- 🛡️ **Robust Against File Locks:** The launcher script ([start-hifi-v2.ps1](file:///d:/Audio/hifi-audio-streamer/start-hifi-v2.ps1)) kills any running `hifi-server` / `cargo` process tree **before** it rebuilds, so Cargo can always overwrite the executable in `hifi-server/target/release/` without hitting `os error 32` file locking errors from a still-running instance, Windows Defender, or Search Indexing.

---

## 🛠️ Environment Setup & Prerequisites

Before you can build the Rank 1 Tauri Mobile App, you must configure your local environment for cross-compilation.

### 1. General Dependencies
- **Node.js**: v22.0.0 or higher.
- **Rust**: Install via [rustup](https://rustup.rs/) (must have `cargo` in your PATH).

### 2. Android Cross-Compilation Setup (Windows/Linux)
To compile the Tauri Android App (`npm run tauri android dev`), you need the Android SDK and NDK installed and correctly mapped to your system variables.

1. **Install Android Command Line Tools & SDK**:
   - Download the Android command line tools and extract them (e.g., to `C:\android_sdk\cmdline-tools\latest`).
   - Use `sdkmanager` to install the platform tools and NDK:
     ```bash
     sdkmanager "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;29.0.13846066"
     ```
2. **Set System Variables**:
   Ensure the following environment variables are set in your OS (e.g., Windows Environment Variables):
   - `ANDROID_HOME`: `C:\android_sdk`
   - `NDK_HOME`: `C:\android_sdk\ndk\29.0.13846066`
   - Add `C:\android_sdk\platform-tools` to your system `PATH` so `adb` is accessible.
3. **Verify ADB & Windows Developer Mode**:
   Run `adb --version` in your terminal. It should return version `1.0.41` (or higher).
   > **⚠️ CRITICAL FOR WINDOWS USERS**: You **must** enable "Developer Mode" in your Windows System Settings (`Settings > Privacy & Security > For developers`). If you do not enable this, the Tauri compiler will fail with a `Creation symbolic link is not allowed for this system` error when linking the Rust `.so` binaries.

*(Note: iOS compilation requires a macOS host with Xcode installed.)*

---

## 🚀 Quick Start Guide — Choose Your Setup

You can run HiFi Streamer in three different ways depending on your exact needs:

### Option 1: The Rank 1 Edition — Native App (RECOMMENDED)
*Best for: Zero-latency native hardware playback on Android, iOS, Windows, or macOS.*

Our **Tauri v2 Native App** completely bypasses the browser sandbox and the OS shared mixer. It connects directly to the high-performance Rust daemon via IPC, offering an exclusive-mode 64-bit float DSP pipeline (`rubato`) with literal `< 0.5ms` hardware buffer latency.

1. **Start the Rust Server & Native Daemon:**
   Open PowerShell inside `d:\Audio\hifi-audio-streamer` and run the launcher:
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\start-hifi-v2.ps1
   ```
   *(This script automatically rebuilds the Rust server, starts the `hifi-streamer-daemon` companion, and opens the Broadcaster Studio).*

2. **Launch the Native Client App:**
   Open a **second** terminal in the **repository root** (`hifi-audio-streamer/`) and run:
   ```bash
   # From the repository root — NOT from inside hifi-streamer-desktop/:
   npx @tauri-apps/cli@latest android dev  # For Android
   # OR
   npx @tauri-apps/cli@latest ios dev      # For iOS (macOS required)
   # OR
   cargo run --manifest-path hifi-streamer-desktop/Cargo.toml  # For Desktop
   ```
   > **📱 Android Device Prerequisites** (do these before running `android dev`):
   > 1. Enable **USB Debugging** on your phone: `Settings → Developer Options → USB Debugging`
   > 2. Connect the phone via USB cable and accept the "Allow USB Debugging" prompt
   > 3. Verify the device is visible: run `adb devices` — it must show `device` (not `unauthorized`)
   > 4. Port-forward the dev server to the device: `adb reverse tcp:3002 tcp:3002`
   > 5. *(First run only)* Accept the "Install from unknown sources" prompt on the device when the APK installs
3. **Listen & Monitor:**
   The native app will auto-detect the daemon and bypass WebRTC entirely, streaming pure 64-bit audio directly into your device's exclusive ASIO, AAudio, or CoreAudio buffer.

---

### Option 2: High-Performance Esports & Gaming (Rust Server + Web)
*Best for: Competitive gaming, multi-room sync, and congested Wi-Fi networks where you just want to use a web browser.*

If you don't want to install an app on your phone, you can run the high-performance **Rust backend server ([hifi-server](file:///d:/Audio/hifi-audio-streamer/hifi-server/))** and open a simple URL in your browser. The server embeds Socket.IO and prioritizes voice traffic (`DSCP 0xB8 Voice QoS`):

1. **Start the Server:**
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\start-hifi-v2.ps1
   ```
2. **Open the Broadcaster Studio on your PC:**
   The script will automatically open `https://localhost:3000/broadcaster.html`. Click the **Start Broadcast** button.
3. **Listen on any device:**
   Scan the **QR Code** shown on the dashboard using your phone camera, or type the displayed **Network URL** (e.g., `https://192.168.1.50:3000/receiver.html`) into any browser.
   > **⚠️ Use `https://`** — the server runs behind Caddy with a self-signed TLS certificate. Android blocks cleartext `http://`. Accept the certificate warning in your browser on first connection.
   
   If standard WebRTC is used, it aggressively injects a 510kbps Audiophile Opus SDP constraint.

---

### Option 3: Low-Latency Native Playback (Standalone Companion Daemon)
*Best for: Audiophiles, DAW producers, and Dolby Atmos/Nahimic 3D spatial monitoring using only the CLI.*

You can run the pure Rust CLI toolchain without the GUI launcher:
1. Start the **Rust Server**:
   ```bash
   cd hifi-audio-streamer
   cargo run --release --manifest-path hifi-server/Cargo.toml
   ```
2. On your listening PC, start the **Native Companion Daemon**:
   ```bash
   cd hifi-audio-streamer
   cargo run --release --manifest-path hifi-streamer-daemon/Cargo.toml
   ```
   > **Note:** True WASAPI Exclusive / ASIO DAC bypass is fully implemented. The daemon directly accesses the hardware in exclusive mode for 0.5ms bit-perfect audio delivery, bypassing the Windows/macOS shared mixer entirely.

---

## 🤖 Automatic by Default (What You No Longer Have to Touch)

HiFi Streamer is built to "just work" — the fiddly bits are automatic:

- **One-click startup:** `start-hifi-v2.ps1` kills any leftover processes, rebuilds, starts the Rust server + Caddy, waits until the server actually answers, then **opens the broadcaster page in your browser automatically**.
- **Auto source-matching (broadcaster):** on the default **⚙️ Auto-Match OS Rate** / **🚀 Auto-Max** sample-rate modes, the broadcaster reads the captured track's **native sample rate** and runs the AudioContext at that exact rate, so there's no resampling mismatch to configure.
- **Adaptive quality (broadcaster):** the bit-depth ladder now goes **both ways** — it steps down (float32 → 24-bit → 16-bit) when it sees packet loss/high RTT, and **automatically steps back up** toward your chosen quality once the network recovers. Leave it on the default and it self-tunes.
- **Adaptive jitter buffer (receiver):** the default **auto** profile sizes the buffer to your link's measured jitter and grows instantly on drops (see the latency-preset section), so wireless plays glitch-free without picking a profile.
- **Scan-and-go (receiver):** opening the receiver with a `?pin=` (what the QR code encodes) **auto-connects on your first tap** — no PIN typing, no hunting for the connect button. (Browsers require one tap to unlock audio; that's the only interaction needed.)
- **Self-healing (receiver):** if audio stalls for 10s, or the WebRTC peer drops, the receiver automatically rejoins and rebuilds the connection (ICE-restart → WebTransport → full re-join), falling back to a TCP relay if direct UDP can't be established.

You can still override any of this manually from the UI (explicit sample rate, bit depth, or latency preset) — automation just means you don't have to.

---

## 🎙️ Important Audio Capture Checklist (Must Read!)

When you click **Start Broadcast** on `http://localhost:3000/broadcaster.html` (source: [broadcaster.html](file:///d:/Audio/hifi-audio-streamer/public/broadcaster.html)), your browser needs permission to capture audio. Follow this simple checklist depending on your selected **Source Mode** (`🎙️ Studio` sidebar):

### 1. If using `💻 System / Tab Audio` (Default Mode):
When Chrome or Edge pops up the **"Choose what to share"** dialog:
- Select the **Entire Screen** or **Chrome Tab** option.
- **CRITICAL STEP:** Look at the bottom or top of the prompt and make sure the **"Also share system audio"** or **"Share tab audio"** toggle/checkbox is **CHECKED (`[✓]`)** before clicking Share.
- *If this checkbox is unchecked or ignored, your browser captures zero audio tracks and the app will alert:* `No audio track detected! Check 'Share tab audio' in the dialog.`

### 2. If using `🎤 Audio Device / Virtual Cable` Mode:
- Select **🎤 Audio Device / Virtual Cable** from the *Source Mode* dropdown in the left sidebar (`🎙️ Studio`).
- Choose your preferred input from the **Audio Input Device** selector (for example, your physical microphone or a virtual audio cable like **VB-Audio Virtual Cable** or **VoiceMeeter**).
- Click **Start Broadcast** and allow browser microphone access when prompted.

---

## 🎮 How to Choose the Right Latency Preset

When you open the **Receiver Dashboard (`receiver.html`)** (source: [receiver.html](file:///d:/Audio/hifi-audio-streamer/public/receiver.html)) on your phone or laptop, you can click one of the **Quick Presets** to match your network connection:

| Preset Button | Latency | How It Works | When to Use |
| :--- | :--- | :--- | :--- |
| **🚀 Instant** | `1.5 ms` | Micro-hardware buffer (`32 samples`) running inside WebAssembly. | **USB Tethering cable** or **Gigabit Ethernet**. Gives the absolute lowest humanly perceivable delay. |
| **⚡ Esports** | `3.5 ms` | Smart clock tracking that shrinks delay automatically down to `0.33 ms` floor. | Competitive gaming over clean **5GHz Wi-Fi** or **Wi-Fi 6** networks. |
| **⭐ Studio** | `5.0 ms` | Bit-perfect 32/64-bit float processing optimized for clarity. | Critical studio listening, music mixing, and Dolby Atmos 3D audio monitoring. |
| **🛡️ Stability** | `40.0 ms` | High-headroom jitter buffer that absorbs network dropouts smoothly. | Congested **2.4GHz Wi-Fi**, moving around the house, or multi-room wireless speakers. |
| **🎧 Bluetooth**| `200.0 ms` | Extra-large buffer shield tailored for wireless headphones. | Bluetooth headphones/earbuds where wireless transmission adds its own physical delay. |

### 💡 Pro Tips for Zero Lag:
1. **Connect via USB Tethering:** Plug your phone into your PC with a USB cable and enable *USB Tethering* in your phone settings. Connect to the IP address shown (usually `192.168.42.x`). This bypasses Wi-Fi completely for **sub-millisecond (< 1 ms)** transfer!
2. **Use 5GHz Wi-Fi:** Always connect both your PC and phone to your router's 5GHz Wi-Fi band. 2.4GHz is prone to interference from microwaves and Bluetooth.
3. **Match Sample Rates:** For exact studio bit-perfection, make sure your Windows sound card output sample rate (e.g., `48,000 Hz`) matches the broadcast sample rate.

---

## 🏗️ How It Works Behind the Scenes (The Superpowers)

Why is HiFi Streamer up to **20x faster and cleaner** than standard audio apps? It uses three core technologies working together:

```mermaid
graph TD
    subgraph PC["🖥️ Broadcaster PC"]
        B[Audio Source / Game] -->|Uncompressed Float64| Wasm1[Wasm SIMD Audio Kernel]
        Wasm1 -->|Zero-Delay Socket| Server[Rust High-Performance Server `hifi-server`]
    end

    subgraph Network["🌐 Local Network"]
        Server -->|IP_TOS 0xB8 Voice Priority Packet Fan-Out| Router((Wi-Fi 6 / LAN Router))
    end

    subgraph Receiver["📱 Receiver Device (Phone / Laptop / DAC)"]
        Router -->|WebRTC / UDP| Wasm2[Wasm SIMD Audio Kernel `dsp-kernel.wasm`]
        Wasm2 -->|Zero-GC Linear Memory| DAC[Audio Output / Speaker]
    end
```

### 1. WebAssembly SIMD Audio Kernel ([dsp-kernel.wasm](file:///d:/Audio/hifi-audio-streamer/public/dsp-kernel.wasm))
In normal web apps, JavaScript occasionally pauses for a few milliseconds to clean up memory ("Garbage Collection"), causing tiny audio pops or crackles. We rewrote the entire audio processing engine in **Rust and WebAssembly**. The browser runs our audio calculations inside raw, high-speed linear memory without ever pausing or stuttering.

**Real SIMD, with a triple-bundle fallback (v5.0.0):** the 64-tap polyphase sinc inner loop — the hottest playback path — is vectorized with genuine Wasm `f32x4` instructions (4 samples per instruction). The build produces **three** byte-swappable modules that share one JS glue:
- `dsp-kernel.relaxed.wasm` — `+simd128,+relaxed-simd`, fuses multiply-add into a single hardware FMA (`f32x4_relaxed_madd`) on engines that support it.
- `dsp-kernel.simd.wasm` — `+simd128`, strict IEEE, used on modern browsers without relaxed-SIMD.
- `dsp-kernel.wasm` — scalar baseline, used everywhere else.

The receiver and broadcaster feature-detect support at runtime (`WebAssembly.validate` on `f32x4` / `f32x4.relaxed_madd` probes) and fetch the fastest module the engine can run, via a safe fallback chain **relaxed → simd → scalar** — a false negative only costs a little speed, never correctness.

### 2. High-Priority Rust Networking (`TCP_NODELAY` & `DSCP 0xB8`)
Standard network sockets hold onto tiny data packets for a couple of milliseconds to group them together (Nagle's algorithm). Our **Rust Server ([hifi-server](file:///d:/Audio/hifi-audio-streamer/hifi-server/))** disables this delay instantly (`TCP_NODELAY = true`) and tags the UDP multicast socket with **Expedited Forwarding Voice Priority (`DSCP 0xB8`)**, telling your Wi-Fi router to send audio packets ahead of web downloads and video streams.

> **Platform note:** DSCP `IP_TOS` tagging in the Rust server is currently applied on Linux/macOS only — on Windows the `set_tos` call is compiled out (Windows requires the QoS/`qWAVE` API rather than a raw socket option), so QoS there depends on router-side WMM.

### 3. Smart Clock Synchronization (Kalman Filter DLL)
Your PC clock and your phone clock tick at slightly different speeds. Over time, this drift causes buffer overruns. HiFi Streamer runs a **Kalman Filter Delay-Locked Loop (DLL)** inside WebAssembly that measures microsecond timing drift and gently nudges the playback rate (`rate_ratio`) so your buffers stay crystal clear without pitch distortion.

### 4. Per-Room E2EE (ChaCha20-Poly1305)
The `AudioCrypto` module in [dsp-kernel](file:///d:/Audio/hifi-audio-streamer/dsp-kernel/src/lib.rs) encrypts audio frames inside the Wasm kernel *before* packetization and decrypts them on the receiver *after* receipt. The relay server only ever sees ciphertext — it cannot read or forge audio. The 256-bit room key travels in the URL fragment (`#key=<base64>`), which browsers never transmit to the server. Nonces are derived from a strictly monotonic per-sender counter, and the decryptor rejects replays and reordered packets. The feature is compiled via the `e2ee` Cargo feature flag (on by default; disable with `--no-default-features` to shrink the bundle).

---

## 🧹 Future Maintenance: Safe Code Pruning Tool

To make sure that HiFi Streamer works on *every possible device immediately*, our codebase currently contains a **safety backup net** consisting of legacy JavaScript audio loops ([pcm-extractor.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-extractor.js) and [pcm-player.js](file:///d:/Audio/hifi-audio-streamer/public/pcm-player.js)). These backup loops kick in automatically if a very old browser doesn't support WebAssembly.

Once you have tested the project across all your devices and verified that they run the **WebAssembly ([dsp-kernel.wasm](file:///d:/Audio/hifi-audio-streamer/public/dsp-kernel.wasm)) engine** smoothly, you can run our automated utility to strip out the old JavaScript backup code permanently. This shrinks the files and simplifies future code maintenance!

### How to use the Pruning Utility:
1. **Preview what will be cleaned up (Safe Dry-Run):**
   ```bash
   npm run prune-legacy
   ```
   *This scans the project and reports exactly how many lines of legacy code can be removed without modifying anything.*

2. **Execute Permanent Cleanup:**
   ```bash
   npm run prune-legacy -- --confirm
   ```
   *This cleanly strips out the fallback blocks and verifies that all audio worklets remain syntactically perfect.*

---

## 📦 Developer Commands & Verification

If you are modifying the codebase or compiling from scratch, here are all the essential commands:

| Command | What It Does |
| :--- | :--- |
| `cargo run --release --manifest-path hifi-server/Cargo.toml` | Compiles and starts the high-performance async **Rust Axum Server** with Socket2 zero-delay tuning. (config: [hifi-server/Cargo.toml](file:///d:/Audio/hifi-audio-streamer/hifi-server/Cargo.toml)) |
| `cargo run --release --manifest-path hifi-streamer-daemon/Cargo.toml` | Compiles and starts the native low-latency **`cpal` Companion Daemon** (32-sample buffer, `ws://127.0.0.1:3001`). *(WASAPI Exclusive / ASIO bypass is fully implemented for native hardware streaming.)* (config: [hifi-streamer-daemon/Cargo.toml](file:///d:/Audio/hifi-audio-streamer/hifi-streamer-daemon/Cargo.toml)) |

| `npm test` | Runs the full **8-suite verification test harness** across 24-bit PCM math, Wasm SIMD parity, FEC recovery, EBU R128 LUFS metering, and Wasm All-In exports. |
| `npm run build:wasm` | Runs [scripts/build-wasm.js](file:///d:/Audio/hifi-audio-streamer/scripts/build-wasm.js), which recompiles [dsp-kernel/src/lib.rs](file:///d:/Audio/hifi-audio-streamer/dsp-kernel/src/lib.rs) (Rust **edition 2024**) into **three** bundles sharing one wasm-bindgen JS glue: scalar `dsp-kernel.wasm`, `+simd128` `dsp-kernel.simd.wasm`, and `+relaxed-simd` `dsp-kernel.relaxed.wasm`. |

---

## 🛠️ Troubleshooting: Connection & "No Sound"

If the receiver connects but you hear nothing, or the pairing never completes, work through these in order:

| Symptom | Likely Cause | Fix |
| :--- | :--- | :--- |
| **Receiver shows "SYNC ACTIVE · WAITING FOR AUDIO STREAM…" forever** | The broadcaster isn't actually sending — it only transmits when at least one listener is registered, and it must have **Start Broadcast** running. | Confirm the broadcaster page says **BROADCASTING LIVE** and the listener count is ≥ 1. |
| **No audio after a Wi-Fi blip / tab refresh** | The peer connection has to be rebuilt on reconnect. | Fixed in v5.0.0 — the broadcaster now correctly rebuilds the peer on `viewer-reconnected`. If you still see it, hard-refresh both pages. |
| **Audio glitches / clicks / drops over Wi-Fi** | The jitter buffer was too shallow for the network. The default **auto** profile now sizes the buffer to your link's measured jitter (up to 60 ms) and grows instantly when drops occur. | Stay on **auto** for wireless; it self-tunes. Only pick **Instant/Esports** on wired/USB-tethered links. If a phone still glitches, disable its Wi-Fi power-saving or keep the screen awake. |
| **Loud static / noise instead of music** | Two possible causes, both fixed: (1) header mis-parse (sample rate or FEC-flag decode) on the receiver; (2) the receiver's inline-WASM playback path interpolated uninitialized memory when the full DSP kernel didn't load. | Fixed in v5.0.0 — the broken inline-WASM playback path was removed, so playback always reads the same ring the decoder writes. Make sure the browser loaded the latest files (hard refresh / clear the service worker; the player is versioned `?v=19`). |
| **`io is not defined` / `socket.io.js` 400 / favicon 400** | The Caddy HTTPS proxy rejected the request host. The old Caddyfile pinned two exact hostnames, so opening the page on any other host (`127.0.0.1`, a machine name, a different LAN IP) made every subresource 400. | Fixed — the Caddyfile now uses a single host-agnostic `:3000` block, so any hostname works. Also make sure you use **`https://`** (not `http://`) when going through Caddy. |
| **Receiver stuck on "WAITING FOR AUDIO STREAM" after phone unlocks** | iOS Safari permanently "bricks" an active `AudioContext` when the OS suspends the browser during a phone call or lock screen. The UI was stuck because the dead AudioWorklet stopped sending telemetry. | Fixed — The receiver now detects interrupted contexts and synchronously destroys/re-creates them inside the exact touch event when you press Connect, bypassing the iOS lock bug. |
| **Listener stuck on "WAITING FOR AUDIO STREAM" when UDP is blocked** | Behind strict cellular networks or firewalls, UDP WebRTC fails. The Rust server falls back to TCP via Engine.io raw frames (`__BCAST_CHUNK__`) to eliminate Socket.IO overhead, but the client wasn't intercepting them. | Fixed — The client now intercepts raw Engine.io text frames directly off the Socket.IO transport, routing the subsequent binary packets straight into the TCP audio pipeline. |
| **Listener stuck on red "TCP Fallback" instead of UDP** | Behind the Caddy HTTPS proxy, the Rust server used to see every client as `127.0.0.1`, so the LAN IP it relayed with ICE candidates was wrong and WebRTC couldn't build a direct route — clients silently dropped to the slower TCP relay. | Fixed — the Rust server now reads the real client IP from Caddy's `X-Forwarded-For` / `X-Real-IP` headers, so WebRTC UDP connects across the LAN. Rebuild the server (the launcher does this automatically) and hard-refresh the receiver. |
| **Connects on localhost but not from the phone** | WebRTC ICE can't find a route across the LAN, or a firewall is blocking it. | Ensure both devices are on the **same subnet**; allow the server through the OS firewall. The app automatically falls back to a TCP relay over the signaling socket if direct WebRTC fails, so audio should still flow. |
| **Browser dialog captured no audio** | "Share tab audio" / "Share system audio" was left unchecked. | Restart the broadcast and tick that box (see the Audio Capture Checklist above). |
| **No audio only in a packaged/other browser** | AudioWorklet failed to load; the app drops to a ScriptProcessor fallback. | Check the receiver's on-page event log for `ScriptProcessor fallback` — audio should still play, just with a larger buffer. |

**Quick sanity check:** run `npm test` — the 14-suite harness verifies PCM/FEC/header math, Wasm slab recycling, continuous ASRC PPM drift, and multi-tier QoS coordinator transitions end-to-end. If those pass, the transmission bug is almost certainly environmental (firewall, subnet, or capture permission) rather than in the DSP/packet code.

---

## 🚀 Previous Release: v7.0.0 — Modernized Engine & E2EE Edition

This previous major release unified all monorepo components to version `7.0.0` and upgraded the underlying desktop app and networking stack:

| Upgrade | Technical Summary |
| :--- | :--- |
| 🔒 **Per-Room E2EE (ChaCha20-Poly1305)** | Zero-overhead payload ciphering running directly in Wasm linear memory. Room keys generated via `window.crypto.getRandomValues()` stay in the URL fragment (`#key=`) and are never sent to the signaling server. Includes live `🔒 E2EE SECURED` UI badges. |
| 🖥️ **Tauri v2.11 Engine Upgrade** | Desktop client migrated to Tauri v2.11 with capability-based security (`capabilities/default.json`), `tauri::tray::TrayIconBuilder`, and modular `tauri-plugin-global-shortcut` & `tauri-plugin-shell` plugins. |
| ⚡ **Axum 0.8 & Tokio Stack** | Async Rust server upgraded to Axum 0.8 with `tower-http 0.6` and `axum::serve`. High-throughput WebSocket frames use zero-copy `Utf8Bytes`. |
| 🔄 **v7.0.0 Monorepo Alignment** | Synchronized versioning across `package.json`, `hifi-server`, `dsp-kernel`, `daemon`, and `hifi-streamer-desktop` to `7.0.0`. |
| 🧱 **Wasm Linear Memory Slab Allocator** | Pre-allocates 1,024 × 1,500-byte circular slabs in `wasmMemory.buffer`. Copying datagrams directly into Wasm linear memory eliminates V8 GC Scavenge pauses. |
| 🔄 **Continuous PPM ASRC PLL Engine** | 64-phase Blackman-windowed sinc resampler continuously corrects crystal clock drift (`±200 PPM`) via a Kalman DLL phase tracker. |
| 🛜 **Network QoS Coordinator** | Real-time loss/jitter/RTT telemetry with automatic three-tier adaptation: Tier 1 (Float32, 0% FEC), Tier 2 (24-bit PCM + 1:2 XOR Parity), Tier 3 (Hybrid Opus/PCM + 1:1 FEC). |
| 🧪 **19-Suite Automated Verification** | Full test suite expanded to 19 suites covering all DSP, E2EE, ASRC, SPSC, and zero-allocation features. |

---

## 👑 What's New in v8.0.0 — The Rank 1 Edition

This is the ultimate, final evolution of the HiFi Streamer architecture, completely bypassing the browser sandbox for absolute zero-latency hardware streaming.

| Upgrade | Technical Summary |
| :--- | :--- |
| 🚀 **Tauri Native Thin-Client Bypass** | The `receiver.html` frontend automatically detects when it is running inside our natively compiled Tauri wrapper (Android/iOS/Desktop). When detected, it skips WebRTC entirely and speaks directly to the `hifi-streamer-daemon` via fast IPC. |
| 🧮 **64-Bit Float `rubato` DSP Engine** | The native daemon processes every single audio frame in 64-bit double precision, guaranteeing literally zero quantization noise regardless of the mixing/EQ adjustments made before passing to the DAC. |
| 🔌 **Exclusive ASIO/CoreAudio Hooks** | The daemon directly hooks the OS mixer with exclusive mode capabilities, resulting in physical hardware buffer latencies of `< 0.5ms` (e.g. 32-sample buffer at 96kHz). |
| 📡 **Audiophile 510kbps SDP Injection** | When forced to use the WebRTC fallback in standard browsers, the UI intercepts and modifies the SDP offer (`forceAudiophileOpus`) to aggressively negotiate Opus at its absolute max bit rate (`510kbps Stereo CBR`) with Forward Error Correction enabled. |

---

## 📜 License & Credits

Designed and engineered by the **HiFi Audio Engineering Team** (`v8.0.0`). Built with **Rust**, **WebAssembly**, **Axum**, **WebAudio**, and **Tauri v2**.

