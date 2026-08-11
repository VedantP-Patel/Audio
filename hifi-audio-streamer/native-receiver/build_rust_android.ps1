param(
    [switch]$Release
)

$ErrorActionPreference = "Stop"

Write-Host "Building Rust Core for Android..." -ForegroundColor Cyan

Set-Location "d:\Audio\hifi-audio-streamer\native-receiver\rust-core"

# Ensure cargo-ndk is installed
Write-Host "Checking for cargo-ndk..."
cargo install cargo-ndk | Out-Null

# Ensure targets are added
rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android

$Profile = if ($Release) { "--release" } else { "" }

Write-Host "Compiling with cargo-ndk..."
$env:PATH = "C:\Users\Vedan\AppData\Local\Android\Sdk\cmake\3.22.1\bin;" + $env:PATH
$env:ANDROID_NDK_HOME = "C:\Users\Vedan\AppData\Local\Android\Sdk\ndk\28.2.13676358"
$env:ANDROID_NDK_ROOT = $env:ANDROID_NDK_HOME
$env:ANDROID_NDK = $env:ANDROID_NDK_HOME
$env:CMAKE_GENERATOR = "Ninja"
$env:CMAKE_MAKE_PROGRAM = "C:\Users\Vedan\AppData\Local\Android\Sdk\cmake\3.22.1\bin\ninja.exe"
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o ../app/src/main/jniLibs build $Profile

Write-Host "Build Complete! .so files placed in jniLibs." -ForegroundColor Green

Write-Host "Copying libc++_shared.so to jniLibs..."
$NDK_HOME = "C:\Users\Vedan\AppData\Local\Android\Sdk\ndk\28.2.13676358"
Copy-Item "$NDK_HOME\toolchains\llvm\prebuilt\windows-x86_64\sysroot\usr\lib\aarch64-linux-android\libc++_shared.so" -Destination "..\app\src\main\jniLibs\arm64-v8a\" -Force -ErrorAction SilentlyContinue
Copy-Item "$NDK_HOME\toolchains\llvm\prebuilt\windows-x86_64\sysroot\usr\lib\arm-linux-androideabi\libc++_shared.so" -Destination "..\app\src\main\jniLibs\armeabi-v7a\" -Force -ErrorAction SilentlyContinue
Copy-Item "$NDK_HOME\toolchains\llvm\prebuilt\windows-x86_64\sysroot\usr\lib\x86_64-linux-android\libc++_shared.so" -Destination "..\app\src\main\jniLibs\x86_64\" -Force -ErrorAction SilentlyContinue
