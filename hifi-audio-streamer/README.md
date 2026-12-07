# HiFi Audio Streamer Workspace (`v9.0.0`)

**Bit-perfect, synchronized multi-device audio streaming over your local network.**

- **End Users (Zero Dependencies):** Download **`HiFi-Audio-Streamer-Windows-Portable.zip`** and **`HiFi-Receive-Android-arm64-v8a.apk`** from [**GitHub Releases**](https://github.com/VedantP-Patel/Audio/releases/latest) and double-click `start.bat`. Full walkthrough in [**`docs/SETUP_GUIDE.md`**](../docs/SETUP_GUIDE.md).
- **Architecture & Graphs:** See [**`docs/ARCHITECTURE.md`**](../docs/ARCHITECTURE.md) for Mermaid topology, crate dependency, adaptive codec, and clock-sync diagrams.

---

## Launcher (`start.bat` / `start.ps1`)

Works identically inside an extracted **Portable Release** folder and inside a **developer source checkout**:

```bat
start.bat                         :: Auto mode (24-bit PCM 1-4 devices -> Opus), Wi-Fi SMART mode
start.bat -Pin 12345678           :: Custom 8-digit Room PIN (default: 52460288)
start.bat -Format opus_lowlatency :: Force Opus low-latency stream
start.bat -Usb                    :: ADB USB port forwarding (ULTRA_USB mode)
start.bat -InstallApk             :: Reinstall local APK onto all ADB-connected phones
start.bat -NoPhone                :: PC server + Desktop Broadcaster only
start.bat -ServerOnly             :: Headless hifi-server only
start.bat -Rebuild                :: Rebuild Vite frontend + Rust release binaries
```

---

## Build from Source

```powershell
# 1. Frontend, WASM SIMD kernels & AudioWorklets
npm ci
npm run build

# 2. Windows server & Tauri Desktop Broadcaster
cargo build --release -p hifi-server -p hifi-streamer-desktop

# 3. Android Native Receiver APK
cd native-receiver/rust-core
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o ../app/src/main/jniLibs build --release
cd ..
./gradlew assembleDebug
```

## Run Tests & Lint

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --release -p hifi-core -p hifi-server -p dsp-kernel -p latency-probe
cargo test --release -p hifi-streamer-desktop --lib
npm test
```

## Docker (Linux Server)

```bash
docker compose up --build
```
