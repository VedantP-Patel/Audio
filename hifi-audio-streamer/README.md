# HiFi Audio Streamer (`v9.0.0`)

**Bit-perfect, synchronized multi-device audio streaming over your local network.**

- **End users (no Rust / Node.js / Android Studio required):** Download the prebuilt **Windows Portable ZIP** and **Android APK** from [**GitHub Releases**](https://github.com/VedantP-Patel/Audio/releases/latest) and double-click `start.bat`.
- **Developers:** Build, test, and deploy Windows, WASM, Android, and Docker targets from this directory.

---

## Quick Start — Zero Dependencies (Prebuilt Release)

1. Download **`HiFi-Audio-Streamer-Windows-Portable.zip`** and extract it to a folder on your Windows 10/11 PC.
2. Double-click **`start.bat`**.
   - Starts `hifi-server.exe` (HTTP `:3000`, UDP `:41234`, RTCP `:41235`) and `hifi-streamer-desktop-bin.exe --autostart`.
   - Allow **Windows Defender Firewall** on Private networks when prompted.
3. On Android, install **`HiFi-Receive-Android-arm64-v8a.apk`** (or `universal.apk`), connect to the same Wi-Fi/hotspot (or **USB Tethering**), allow **Local Network Access** on Android 17+, and tap **Connect** (auto-discovered via LAN beacon/mDNS, or scan the QR code / enter IP + 8-digit PIN).
4. On iOS or other browsers, open `http://<PC-LAN-IP>:3000/receiver.html`.

---

## `start.bat` / `start.ps1` Options

`start.bat` wraps `start.ps1` and works both inside a extracted **Portable Release** folder and inside a **developer source checkout**:

```bat
start.bat                                  :: Auto mode (24-bit PCM 1-4 devices -> Dynamic Opus), Wi-Fi SMART mode
start.bat -Pin 12345678                    :: Custom 8-digit Room PIN (default: 52460288)
start.bat -Format opus_lowlatency          :: Force Opus low-latency stream
start.bat -Usb                             :: Use ADB USB port forwarding (ULTRA_USB mode)
start.bat -InstallApk                      :: Reinstall local APK onto all ADB-connected phones before launch
start.bat -NoPhone                         :: Start PC server + desktop broadcaster only
start.bat -ServerOnly                      :: Start hifi-server only (headless / browser mode)
start.bat -Rebuild                         :: Rebuild frontend + Rust release binaries before starting
```

---

## Building from Source (Developers)

### Prerequisites
- **Rust** `1.88+` with `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`)
- **Node.js** `22+` and `npm`
- **wasm-bindgen-cli** matching `Cargo.lock` (`cargo install wasm-bindgen-cli --version 0.2.127 --locked`)
- **Windows GNU/MSVC toolchain** (for `hifi-streamer-desktop`, MSYS2 UCRT64 `x86_64-w64-mingw32` or MSVC + Windows SDK)
- **Android (optional, only to compile the APK):** JDK `25`, Android SDK + NDK `28.2.13676358`, CMake `3.22.1`, `cargo-ndk`, and Android Rust targets (`aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`)

### 1. Build Frontend & WASM Kernels
```powershell
npm ci
npm run build
```
This compiles `dsp-kernel` (scalar, `simd128`, `relaxed-simd`), `wasm-pcm-extractor`, AudioWorklets (`public/pcm-extractor.js`, `public/pcm-player.js`), and the Vite bundle into `dist/`.

### 2. Build Host Server & Desktop Broadcaster
```powershell
cargo build --release -p hifi-server -p hifi-streamer-desktop
```
Outputs:
- `target/release/hifi-server.exe`
- `target/release/hifi-streamer-desktop-bin.exe`

### 3. Build Android Native Receiver APK
```powershell
cd native-receiver/rust-core
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o ../app/src/main/jniLibs build --release
cd ..
./gradlew assembleDebug   # or assembleRelease
```

### 4. Run Tests & Static Checks
```powershell
# Rust core, server, desktop, DSP kernel & latency probe tests
cargo test --release -p hifi-core -p hifi-server -p latency-probe -p dsp-kernel
cargo test --release -p hifi-streamer-desktop --lib

# Node DSP, golden wire-vector, worklet protocol & static safety checks
npm test
```

### 5. Docker (Linux Server Only)
```bash
docker compose up --build
```

---

## Troubleshooting

- **Android connects in UI, but no audio or keeps reconnecting (`Android 17+`):** Ensure **Local Network Access** is allowed for **HiFi Receive** in Android App Info / Permissions.
- **No listeners / cannot reach `:3000` or UDP `:41234`:** Allow `hifi-server.exe` and `hifi-streamer-desktop-bin.exe` through Windows Firewall on Private networks, and make sure Wi-Fi AP/Client Isolation is disabled on your router/hotspot.
- **Lowest wireless jitter / latency:** Enable **USB Tethering** on the Android device (`Settings -> USB Tethering ON`) and select the USB adapter URL in the Network Hub, or run `start.bat -Usb` when using ADB.
- **Browser receivers on mobile:** Uncheck **Hardware WASAPI Direct Mode** in the Broadcaster sidebar so audio captures through Web Audio / WebRTC for browsers.
