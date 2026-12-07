# Setup & Usage Guide

Whether you want **one-click wireless audio** without installing any programming tools, or want to **compile every Rust/WASM/Android component from source**, follow the matching path below.

---

## 1. Zero-Dependency Quick Start (End Users)

```mermaid
flowchart TD
    DL["1. Download from GitHub Releases<br/>- HiFi-Audio-Streamer-Windows-Portable.zip<br/>- HiFi-Receive-Android-arm64-v8a.apk"]
    WIN["2. Windows 10/11 PC<br/>Extract ZIP & double-click start.bat"]
    FW["Allow Windows Firewall<br/>(Private Networks: TCP 3000, UDP 41234-41235)"]
    CHOOSE{"3. Choose Receiver Type"}
    AND["Android Native App<br/>Install APK & open HiFi Receive"]
    AND17["Android 17+: Tap Allow on<br/>Local Network Access"]
    WEB["Any Browser (iOS / macOS / Linux)<br/>Open http://PC-IP:3000/receiver.html"]
    PLAY["4. Synchronized Audio Playing"]

    DL --> WIN --> FW --> CHOOSE
    CHOOSE -->|Lowest Latency & Best Sync| AND --> AND17 --> PLAY
    CHOOSE -->|Zero Install| WEB --> PLAY
```

### Windows PC (Broadcaster)
1. Go to [**GitHub Releases**](https://github.com/VedantP-Patel/Audio/releases/latest) and download **`HiFi-Audio-Streamer-Windows-Portable.zip`**.
2. Extract the archive to a folder (for example `C:\HiFiAudio\`).
3. Double-click **`start.bat`**.
   - Launches `hifi-server.exe` and `hifi-streamer-desktop-bin.exe` in **Hardware WASAPI Direct Mode** with **Auto** format (`24-bit PCM` for 1–4 clean receivers, scaling smoothly to `Opus` for larger wireless groups).
   - **No Rust, Node.js, MSYS2, or Android SDK is required** (uses Windows 10/11 built-in WebView2).
   - Allow **Windows Defender Firewall** on **Private networks** when prompted.

### Android App (Native Receiver)
1. Download **`HiFi-Receive-Android-arm64-v8a.apk`** (or **`HiFi-Receive-Android-universal.apk`** for older 32-bit / emulator devices) from [**Releases**](https://github.com/VedantP-Patel/Audio/releases/latest).
2. Tap the `.apk` file to install it (enable *"Install unknown apps"* for your browser/file manager if asked).
3. Connect to the same Wi-Fi network or PC hotspot (or plug via USB and turn on **USB Tethering** for minimal jitter).
4. Open **HiFi Receive**:
   - **Android 17+ (`API 37`)**: Accept **Local Network Access** (`ACCESS_LOCAL_NETWORK`) so the app can discover the PC and receive UDP packets.
   - The app auto-discovers your PC, or lets you scan the QR code / enter the LAN IP + 8-digit PIN (default `52460288`).

### Browser / iOS / Other Devices (Zero-Install Web PWA)
1. Open **`http://<PC-LAN-IP>:3000/receiver.html`** (or scan the QR code in the **Network Hub** panel).
2. In the Desktop Broadcaster left sidebar, uncheck **Hardware WASAPI Direct Mode** when streaming to browser receivers so audio routes through Web Audio / WebRTC.

---

## 2. Launcher Flags (`start.bat` / `start.ps1`)

`start.bat` accepts all `start.ps1` flags:

| Command | Effect |
|---|---|
| `start.bat` | Start server + Desktop Broadcaster (`auto` format, `udp`), plus auto-launch ADB phones if connected |
| `start.bat -Pin 12345678` | Set a custom 8-digit Room PIN (default `52460288`) |
| `start.bat -Format opus_lowlatency` | Force Opus low-latency instead of `auto` (`int16`, `int24`, `float32` also supported) |
| `start.bat -NoPhone` | Run PC server + Desktop Broadcaster only (skip ADB phone checks) |
| `start.bat -Usb` | Use ADB USB port forwarding (`ULTRA_USB` mode over `127.0.0.1`) |
| `start.bat -InstallApk` | Reinstall the local APK onto all ADB-connected Android phones before starting |
| `start.bat -ServerOnly` | Start headless `hifi-server` only |
| `start.bat -Rebuild` | Rebuild Vite frontend + Rust release binaries before starting |

---

## 3. Building from Source (Developers)

### Recommended Machine-Wide Toolchain Layout (Windows)
To share one toolchain and package cache across all projects on Windows without path-with-spaces issues:
- `CARGO_HOME` = `C:\toolchains\cargo`
- `RUSTUP_HOME` = `C:\toolchains\rustup`
- `PATH` includes `C:\toolchains\cargo\bin` and `C:\msys64\ucrt64\bin`
- `ANDROID_HOME` = `C:\android_sdk`

### Prerequisites
- **Rust** (`stable`, `>= 1.90`) + `wasm32-unknown-unknown` target
- **Node.js** `22+` and `npm`
- **wasm-bindgen-cli** `0.2.130` (`cargo install wasm-bindgen-cli --version 0.2.130 --locked`)
- **Windows GNU/MSVC C toolchain** (MSYS2 UCRT64 or Visual Studio Build Tools)
- **Android (only for APK builds):** JDK `25`, Android SDK + NDK `28.2.13676358`, CMake `3.22.1`, `cargo-ndk`, targets `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`

### Build Commands (`hifi-audio-streamer/`)
```powershell
# 1. Build WASM DSP kernels, AudioWorklets & Vite frontend (dist/)
npm ci
npm run build

# 2. Build Windows host server & Desktop Broadcaster release binaries
cargo build --release -p hifi-server -p hifi-streamer-desktop

# 3. Build Android JNI libs & APK (optional)
cd native-receiver/rust-core
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o ../app/src/main/jniLibs build --release
cd ..
./gradlew assembleDebug
```

### Automated Verification Commands
```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --release -p hifi-core -p hifi-server -p dsp-kernel -p latency-probe
cargo test --release -p hifi-streamer-desktop --lib
npm test
```

---

## 4. Troubleshooting Matrix

| Symptom | Likely Cause | Fix |
|---|---|---|
| Android stays on "Connecting" or drops on Android 17 | `ACCESS_LOCAL_NETWORK` denied | Open Android **App Info -> Permissions -> Local Network Access -> Allow** (or via ADB: `adb shell appops set com.example.hifireceive ACCESS_LOCAL_NETWORK allow`). |
| QR code / phone cannot reach `:3000` or UDP `:41234` | Windows Firewall blocking Private LAN or router AP isolation | Allow `hifi-server.exe` & `hifi-streamer-desktop-bin.exe` on **Private** networks; disable AP/Client Isolation on Wi-Fi router. |
| Jitter or micro-pauses on congested 2.4 GHz Wi-Fi | High wireless contention | Use 5 GHz Wi-Fi / PC hotspot, or enable **Settings -> USB Tethering ON** on Android and connect over the USB interface. |
| Browser receiver gets silence in Direct Mode | Hardware WASAPI Direct Mode sends raw UDP only | Uncheck **Hardware WASAPI Direct Mode** in the Broadcaster left sidebar for browser receivers. |
| `F5` / `Ctrl+R` accidentally reloads Broadcaster | Default WebView2 browser shortcuts | Disabled automatically in `tauri.conf.json` (`"browserAcceleratorKeys": false`, Tauri `2.13+`). |
