#Requires -Version 5.1
<#
.SYNOPSIS
    Build hifi-receive-core for the three shipped Android ABIs and stage the
    resulting .so files where Gradle expects them.

.DESCRIPTION
    Writes to native-receiver/app/src/main/jniLibs/<abi>/, which is what
    app/build.gradle.kts packages (its `abiFilters` list is arm64-v8a,
    armeabi-v7a and x86_64 — keep the two in step).

    Nothing in this file is specific to one workstation. The SDK, the NDK and
    CMake are discovered at run time, in that order of preference:
      1. an environment variable that is already set (ANDROID_NDK_HOME, ANDROID_HOME, …)
      2. sdk.dir from native-receiver/local.properties
      3. the per-user default install location
    Absolute paths belonging to one machine used to be hard-coded here, the same
    way they used to sit in the checked-in gradle.properties: they break every
    other clone and the CI runner, which has the SDK somewhere else entirely.

.PARAMETER Release
    Build with optimisations. Use this for anything you intend to listen to —
    a debug build of the resampler and the biquads does not keep up in real time.

.PARAMETER Abi
    Build only these ABIs instead of all three. During development one ABI is
    usually all the attached device needs, and it is roughly a third of the wait.
    An APK assembled from a partial jniLibs still installs, but only on a device
    of a staged ABI, so ship from a full run.

.PARAMETER Install
    After a successful Rust build, assemble and install the debug APK on the
    attached device. This replaced a scratch rust-core\build.ps1 that staged a
    *release* .so and then installed a *debug* APK — a mismatch that made
    profiling numbers meaningless. Combine with -Release to profile.
#>
param(
    [switch]$Release,
    [ValidateSet("arm64-v8a", "armeabi-v7a", "x86_64")]
    [string[]]$Abi = @("arm64-v8a", "armeabi-v7a", "x86_64"),
    [switch]$Install
)

$ErrorActionPreference = "Stop"

Write-Host "Building Rust Core for Android..." -ForegroundColor Cyan

# $PSScriptRoot, not a hard-coded d:\Audio\... path: the crate is always the
# sibling of this script, wherever the repository happens to be checked out.
$scriptDir = $PSScriptRoot
if (-not $scriptDir) { $scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Definition }
$crateDir   = Join-Path $scriptDir "rust-core"
$jniLibsDir = Join-Path $scriptDir "app\src\main\jniLibs"

if (-not (Test-Path (Join-Path $crateDir "Cargo.toml"))) {
    Write-Host "ERROR: no Cargo.toml under $crateDir." -ForegroundColor Red
    Exit 1
}

# --- Locate the Android SDK -------------------------------------------------
function Resolve-AndroidSdk {
    foreach ($candidate in @($env:ANDROID_HOME, $env:ANDROID_SDK_ROOT)) {
        if ($candidate -and (Test-Path $candidate)) { return $candidate }
    }
    # local.properties is Gradle's own answer to the same question, so prefer it
    # over guessing: if Gradle builds here, this path is right.
    $localProps = Join-Path $scriptDir "local.properties"
    if (Test-Path $localProps) {
        foreach ($line in Get-Content $localProps) {
            if ($line -match '^\s*sdk\.dir\s*=\s*(.+)$') {
                # Java properties escape ':' and '\' — undo that before use.
                $dir = $matches[1].Trim() -replace '\\:', ':' -replace '\\\\', '\'
                if (Test-Path $dir) { return $dir }
            }
        }
    }
    $default = Join-Path $env:LOCALAPPDATA "Android\Sdk"
    if (Test-Path $default) { return $default }
    return ""
}

$sdkDir = Resolve-AndroidSdk
if (-not $sdkDir) {
    Write-Host "ERROR: Android SDK not found. Set ANDROID_HOME, or put sdk.dir in native-receiver\local.properties." -ForegroundColor Red
    Exit 1
}
Write-Host "  SDK:   $sdkDir"

# --- Locate the NDK ---------------------------------------------------------
# Highest version wins rather than a pinned one: a pin goes stale the first time
# the SDK manager updates, and cargo-ndk only needs *an* NDK new enough for the
# API level. Set ANDROID_NDK_HOME to override.
$ndkHome = ""
foreach ($candidate in @($env:ANDROID_NDK_HOME, $env:ANDROID_NDK_ROOT, $env:ANDROID_NDK)) {
    if ($candidate -and (Test-Path $candidate)) { $ndkHome = $candidate; break }
}
if (-not $ndkHome) {
    $ndkRoot = Join-Path $sdkDir "ndk"
    if (Test-Path $ndkRoot) {
        $newest = Get-ChildItem -Path $ndkRoot -Directory |
            Sort-Object { try { [version]$_.Name } catch { [version]"0.0.0" } } -Descending |
            Select-Object -First 1
        if ($newest) { $ndkHome = $newest.FullName }
    }
}
if (-not $ndkHome) {
    Write-Host "ERROR: no NDK under $sdkDir\ndk. Install one, or set ANDROID_NDK_HOME." -ForegroundColor Red
    Exit 1
}
Write-Host "  NDK:   $(Split-Path -Leaf $ndkHome)"

$env:ANDROID_NDK_HOME = $ndkHome
$env:ANDROID_NDK_ROOT = $ndkHome
$env:ANDROID_NDK      = $ndkHome

# --- CMake / Ninja ----------------------------------------------------------
# oboe builds its C++ through cmake, and the SDK's copy is the one whose ninja
# matches. Absent, we let whatever is on PATH answer for it rather than failing:
# a system cmake works, and it is the build that will complain if neither does.
$cmakeRoot = Join-Path $sdkDir "cmake"
if (Test-Path $cmakeRoot) {
    $newestCmake = Get-ChildItem -Path $cmakeRoot -Directory |
        Sort-Object { try { [version]$_.Name } catch { [version]"0.0.0" } } -Descending |
        Select-Object -First 1
    if ($newestCmake) {
        $cmakeBin = Join-Path $newestCmake.FullName "bin"
        $ninja    = Join-Path $cmakeBin "ninja.exe"
        $env:PATH = "$cmakeBin;" + $env:PATH
        $env:CMAKE_GENERATOR = "Ninja"
        if (Test-Path $ninja) { $env:CMAKE_MAKE_PROGRAM = $ninja }
        Write-Host "  CMake: $($newestCmake.Name)"
    }
}

# --- Toolchain --------------------------------------------------------------
# Only install cargo-ndk when it is actually missing. The unconditional
# `cargo install` this replaced re-ran the resolver on every build, and its
# progress output goes to stderr — which PowerShell turns into an ErrorRecord
# under a merged-stream redirect, aborting the script before a line of Rust was
# compiled.
if ($null -eq (Get-Command "cargo-ndk" -ErrorAction SilentlyContinue)) {
    Write-Host "cargo-ndk not found; installing..." -ForegroundColor Yellow
    cargo install cargo-ndk
    if ($LASTEXITCODE -ne 0) {
        Write-Host "ERROR: cargo install cargo-ndk failed." -ForegroundColor Red
        Exit 1
    }
}

# The ABI list drives both the rustup targets and the cargo-ndk invocation, so a
# -Abi that names one architecture cannot silently install the toolchain for
# another. i686 is deliberately absent everywhere: app/build.gradle.kts filters
# it out, so compiling it would be time spent on a .so that never ships.
$abiToTriple = @{
    "arm64-v8a"   = "aarch64-linux-android"
    "armeabi-v7a" = "arm-linux-androideabi"
    "x86_64"      = "x86_64-linux-android"
}
# The Rust target triple for 32-bit ARM is not the same string as the NDK's
# sysroot directory name, which is why this is a second table rather than a reuse
# of $abiToTriple.
$abiToRustTarget = @{
    "arm64-v8a"   = "aarch64-linux-android"
    "armeabi-v7a" = "armv7-linux-androideabi"
    "x86_64"      = "x86_64-linux-android"
}

Write-Host "  ABIs:  $($Abi -join ', ')"
Write-Host "Ensuring rustup targets..."
rustup target add @($Abi | ForEach-Object { $abiToRustTarget[$_] })
if ($LASTEXITCODE -ne 0) {
    Write-Host "ERROR: rustup target add failed." -ForegroundColor Red
    Exit 1
}

# --- Build ------------------------------------------------------------------
$profileArgs = @()
if ($Release) { $profileArgs += "--release" } else {
    Write-Host "NOTE: debug profile. Pass -Release for a build that keeps up in real time." -ForegroundColor Yellow
}
$targetArgs = @($Abi | ForEach-Object { @("-t", $_) })

Write-Host "Compiling with cargo-ndk..."
Push-Location $crateDir
try {
    cargo ndk @targetArgs -o $jniLibsDir build @profileArgs
    $cargoExit = $LASTEXITCODE
} finally {
    Pop-Location
}
if ($cargoExit -ne 0) {
    Write-Host "ERROR: cargo ndk build failed (exit $cargoExit)." -ForegroundColor Red
    Exit $cargoExit
}
Write-Host "Build complete. .so files placed in jniLibs." -ForegroundColor Green

# --- libc++_shared.so -------------------------------------------------------
# oboe is built with the `shared-stdcxx` feature, so the C++ runtime is a shared
# library the .so links against and the APK has to carry. cargo-ndk usually
# stages it; this fills the gap when it does not.
#
# A missing copy is reported rather than swallowed: without libc++_shared.so the
# APK builds and installs and then fails at System.loadLibrary, which is a much
# more expensive way to find out.
$sysroot = Join-Path $ndkHome "toolchains\llvm\prebuilt\windows-x86_64\sysroot\usr\lib"
$missing = @()
foreach ($abiName in $Abi) {
    $dest = Join-Path $jniLibsDir $abiName
    if (-not (Test-Path $dest)) { New-Item -ItemType Directory -Force -Path $dest | Out-Null }
    if (Test-Path (Join-Path $dest "libc++_shared.so")) { continue }
    $src = Join-Path $sysroot "$($abiToTriple[$abiName])\libc++_shared.so"
    if (Test-Path $src) {
        Copy-Item $src -Destination $dest -Force
        Write-Host "  staged libc++_shared.so for $abiName"
    } else {
        $missing += $abiName
    }
}
if ($missing.Count -gt 0) {
    Write-Host "WARNING: libc++_shared.so missing for: $($missing -join ', ')." -ForegroundColor Yellow
    Write-Host "         The APK will build but System.loadLibrary will fail on those ABIs." -ForegroundColor Yellow
}

# --- Optional deploy --------------------------------------------------------
if ($Install) {
    Write-Host "Assembling and installing the debug APK..." -ForegroundColor Cyan
    Push-Location $scriptDir
    try {
        & (Join-Path $scriptDir "gradlew.bat") installDebug --console=plain
        $gradleExit = $LASTEXITCODE
    } finally {
        Pop-Location
    }
    if ($gradleExit -ne 0) {
        Write-Host "ERROR: gradlew installDebug failed (exit $gradleExit)." -ForegroundColor Red
        Exit $gradleExit
    }
}

Write-Host "Done." -ForegroundColor Green
