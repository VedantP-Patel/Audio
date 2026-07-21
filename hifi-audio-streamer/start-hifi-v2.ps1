# start-hifi-v2.ps1  (v2 — hardened process cleanup)
# Launches the Rust hifi-server + Caddy reverse proxy together, with the
# correct PORT/PUBLIC_PORT/PUBLIC_SCHEME so they match your Caddyfile
# (Caddy on :3000 -> proxies to Rust server on :3001).
#
# Build note: this script kills any running hifi-server/cargo tree BEFORE it
# rebuilds, so "cargo run --release" can always overwrite the executable in
# hifi-server\target\release without hitting a Windows file lock (os error 32).
# (The old .cargo/config.toml target-dir override has been removed — builds now
# land in the standard in-repo hifi-server\target\, in sync with what runs here.)
#
# Usage:
#   1. Edit $ProjectRoot and $CaddyConfigDir below for your machine.
#   2. From a terminal in this folder:
#        powershell -ExecutionPolicy Bypass -File .\start-hifi-v2.ps1
#   3. Press Ctrl+C once in this window to stop BOTH processes (and their children).

# ---- EDIT THESE TWO PATHS FOR YOUR MACHINE ----
$ProjectRoot = "D:\Audio\hifi-audio-streamer"   # contains hifi-server\Cargo.toml
$CaddyConfigDir = "D:\Audio\hifi-audio-streamer"    # contains Caddyfile, cert.pem, key.pem
# ------------------------------------------------

function Kill-Tree($procName) {
    # taskkill /T kills the whole process tree (parent + children), not just the one PID.
    # This matters because "cargo run" spawns hifi-server.exe as a CHILD process —
    # stopping just cargo.exe leaves the real server running and locking its own .exe.
    $existing = Get-Process -Name $procName -ErrorAction SilentlyContinue
    if ($existing) {
        Write-Host "==> Found existing $procName, stopping it first..." -ForegroundColor Yellow
        foreach ($p in $existing) {
            taskkill /F /T /PID $p.Id > $null 2>&1
        }
        Start-Sleep -Seconds 1
    }
}

# ---- Clean slate: kill anything left over from a previous run/crash ----
Write-Host "==> Checking for leftover processes..." -ForegroundColor Cyan
Kill-Tree "caddy"
Kill-Tree "hifi-server"
Kill-Tree "cargo"

$env:PORT = "3001"
$env:PUBLIC_PORT = "3000"
$env:PUBLIC_SCHEME = "https"

Write-Host "==> Starting Rust hifi-server on internal port $($env:PORT) (public: $($env:PUBLIC_SCHEME)://<ip>:$($env:PUBLIC_PORT))..." -ForegroundColor Cyan

$serverProc = Start-Process -FilePath "cargo" `
    -ArgumentList "run", "--release", "--manifest-path", "hifi-server\Cargo.toml" `
    -WorkingDirectory $ProjectRoot `
    -PassThru -NoNewWindow

# Give the Rust server a moment to build/bind its port before Caddy starts proxying to it.
# First run will take longer (full compile) — bump this up if Caddy errors about connection refused.
Start-Sleep -Seconds 5

Write-Host "==> Starting Caddy reverse proxy (https on :3000 -> :3001)..." -ForegroundColor Cyan

$caddyProc = Start-Process -FilePath "caddy" `
    -ArgumentList "run", "--config", "Caddyfile" `
    -WorkingDirectory $CaddyConfigDir `
    -PassThru -NoNewWindow

Write-Host ""
Write-Host "Both processes started." -ForegroundColor Green
Write-Host "  Broadcaster: https://localhost:3000/broadcaster.html"
Write-Host "  Receiver (LAN): check the QR code / URL shown on the broadcaster page"
Write-Host ""

# One-click startup: wait until Caddy is actually answering on :3000, then open
# the broadcaster page in the default browser automatically. Poll instead of a
# fixed sleep so we open exactly when the stack is ready (or give up after ~20s).
$broadcasterUrl = "https://localhost:$($env:PUBLIC_PORT)/broadcaster.html"
Write-Host "==> Waiting for the server to become ready..." -ForegroundColor Cyan
$ready = $false
for ($i = 0; $i -lt 40; $i++) {
    try {
        # -SkipCertificateCheck: the LAN cert is self-signed; we only need to know the port answers.
        Invoke-WebRequest -Uri "https://localhost:$($env:PUBLIC_PORT)/api/status" -SkipCertificateCheck -TimeoutSec 2 -UseBasicParsing | Out-Null
        $ready = $true
        break
    } catch {
        Start-Sleep -Milliseconds 500
    }
}
if ($ready) {
    Write-Host "==> Server ready. Opening broadcaster page in your browser..." -ForegroundColor Green
    Start-Process $broadcasterUrl
} else {
    Write-Host "==> Server did not answer in time; open manually: $broadcasterUrl" -ForegroundColor Yellow
}
Write-Host ""
Write-Host "Press Ctrl+C to stop both server and Caddy." -ForegroundColor Yellow

try {
    Wait-Process -Id $serverProc.Id, $caddyProc.Id
}
finally {
    Write-Host ""
    Write-Host "==> Shutting down (killing full process trees)..." -ForegroundColor Cyan
    # /T = kill the process tree, not just the launcher PID. This is the actual fix —
    # without /T, cargo.exe dies but hifi-server.exe (its child) keeps running.
    if ($serverProc -and -not $serverProc.HasExited) {
        taskkill /F /T /PID $serverProc.Id > $null 2>&1
    }
    if ($caddyProc -and -not $caddyProc.HasExited) {
        taskkill /F /T /PID $caddyProc.Id > $null 2>&1
    }
    # Belt-and-suspenders: catch anything that slipped through by name too.
    Kill-Tree "hifi-server"
    Kill-Tree "caddy"
    Write-Host "==> Stopped." -ForegroundColor Green
}
