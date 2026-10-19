# start.ps1 - HiFi Audio Streamer Unified Orchestrator
# Single-entrypoint launcher for Server, Proxy, Desktop Broadcaster, and USB Android Receiver.

param(
    [string]$Pin = "",
    [string]$Key = "",
    [switch]$NoPhone,
    [switch]$NoDesktop,
    [switch]$Dev
)

$ErrorActionPreference = "Continue"
$ProjectRoot = $PSScriptRoot
$CaddyConfigDir = $PSScriptRoot

function Kill-Tree($procName) {
    $procs = Get-CimInstance Win32_Process -Filter "Name like '$procName%'" -ErrorAction SilentlyContinue
    foreach ($p in $procs) {
        if ($procName -eq "caddy" -or ($null -ne $p.CommandLine -and $p.CommandLine -match "hifi")) {
            Write-Host "==> Stopping $($p.Name) ($($p.ProcessId))..." -ForegroundColor Yellow
            taskkill /F /T /PID $p.ProcessId 2>$null | Out-Null
        }
    }
}

Write-Host ""
Write-Host "============================================================" -ForegroundColor Cyan
Write-Host "        HiFi Audio Streamer - Unified Studio Orchestrator    " -ForegroundColor Cyan
Write-Host "============================================================" -ForegroundColor Cyan
Write-Host ""

# Clean up previous instances
Write-Host "==> [1/5] Stopping previous instances..." -ForegroundColor Yellow
Kill-Tree "caddy"
Kill-Tree "node"
Kill-Tree "hifi-server"
Kill-Tree "cargo"
Start-Sleep -Milliseconds 500

$global:startTime = Get-Date
$global:processes = @()

# Smart Android Phone Auto-Detection via ADB
if (-not $NoPhone) {
    Write-Host "==> [2/5] Checking for USB-connected Android phone..." -ForegroundColor Cyan
    $adbCmd = Get-Command "adb" -ErrorAction SilentlyContinue
    $adbPath = if ($adbCmd) { "adb" } elseif (Test-Path "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe") { "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe" } else { "" }

    if ($adbPath) {
        $adbDevices = & $adbPath devices 2>$null
        $phoneFound = $false
        $phoneId = ""
        $isUnauthorized = $false

        foreach ($line in ($adbDevices -split "`r?`n")) {
            if ($line -match '^([a-zA-Z0-9_\-]+)\s+(device|unauthorized|offline)') {
                $phoneId = $matches[1]
                $state = $matches[2]
                $phoneFound = $true
                if ($state -eq "unauthorized") {
                    $isUnauthorized = $true
                }
                break
            }
        }

        if ($phoneFound) {
            if ($isUnauthorized) {
                Write-Host ""
                Write-Host "  >> PHONE DETECTED ($phoneId) BUT UNAUTHORIZED! <<" -ForegroundColor Yellow
                Write-Host "  >> Please check your phone screen, check 'Always allow', and tap 'Allow'." -ForegroundColor Yellow
                Write-Host ""
            } else {
                Write-Host "  [USB] Connected Android device detected: $phoneId" -ForegroundColor Green
                Write-Host "  [USB] Establishing zero-latency ADB tunnels..." -ForegroundColor Cyan
                
                & $adbPath forward tcp:41234 tcp:41234 2>$null
                & $adbPath reverse tcp:3000 tcp:3000 2>$null
                & $adbPath reverse tcp:3001 tcp:3001 2>$null

                # Check for RNDIS USB Tethering IP
                $rndisIp = ""
                $interfaces = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.PrefixOrigin -eq "Dhcp" -and $_.InterfaceAlias -match "Ethernet" }
                foreach ($iface in $interfaces) {
                    if ($iface.IPAddress -match "^(192\.168|10\.)") {
                        $rndisIp = $iface.IPAddress
                        break
                    }
                }

                $extras = @("-e", "TARGET_MODE", "ULTRA_USB")
                if ($Pin) { $extras += @("-e", "TARGET_PIN", $Pin) }
                if ($Key) { $extras += @("-e", "TARGET_KEY", $Key) }
                if ($rndisIp) {
                    Write-Host "  [USB] RNDIS Tethering active ($rndisIp). Launching app with direct IP bypass..." -ForegroundColor Green
                    $extras += @("-e", "TARGET_IP", $rndisIp)
                } else {
                    Write-Host "  [USB] Tethering not detected. Launching app via ADB loopback tunnel (127.0.0.1)..." -ForegroundColor Cyan
                    $extras += @("-e", "TARGET_IP", "127.0.0.1")
                }

                & $adbPath shell am force-stop com.example.hifireceive 2>$null
                & $adbPath shell am start -n com.example.hifireceive/.MainActivity @extras 2>$null | Out-Null
                Write-Host "  [USB] HiFi Receiver app launched in ULTRA_USB Mode (sub-10ms latency)!" -ForegroundColor Green
            }
        } else {
            Write-Host "  [USB] No Android phone connected via USB. Continuing in standard Wi-Fi mode." -ForegroundColor DarkGray
        }
    } else {
        Write-Host "  [USB] ADB platform-tools not found. Skipping USB bridge." -ForegroundColor DarkGray
    }
}

function Start-MultiplexedProcess {
    param(
        [string]$Name,
        [string]$Command,
        [string]$ArgList,
        [string]$WorkDir,
        [ConsoleColor]$Color
    )

    $pinfo = New-Object System.Diagnostics.ProcessStartInfo
    $pinfo.FileName = $Command
    $pinfo.Arguments = $ArgList
    $pinfo.WorkingDirectory = $WorkDir
    $pinfo.RedirectStandardOutput = $true
    $pinfo.RedirectStandardError = $true
    $pinfo.UseShellExecute = $false
    $pinfo.CreateNoWindow = $true

    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $pinfo

    $scriptName = $Name
    $scriptColor = $Color

    $outHandler = {
        $line = $EventArgs.Data
        if ($null -eq $line) { return }
        $uptime = (Get-Date) - $global:startTime
        if ($scriptName -eq "Caddy" -and $uptime.TotalSeconds -lt 3 -and $line -match "connection refused") { return }
        if ($line -match "^\s*warning:" -or $line -match "^\s+-->" -or ($line -match "^\s+\|" -and $line -notmatch "INFO")) { return }
        if ($line.Trim() -ne "") {
            [Console]::ForegroundColor = $Event.MessageData
            [Console]::Write("[$scriptName] ")
            [Console]::ResetColor()
            [Console]::WriteLine($line)
        }
    }.GetNewClosure()

    Register-ObjectEvent -InputObject $proc -EventName OutputDataReceived -Action $outHandler -MessageData $scriptColor | Out-Null
    Register-ObjectEvent -InputObject $proc -EventName ErrorDataReceived  -Action $outHandler -MessageData "DarkGray"   | Out-Null

    $proc.Start() | Out-Null
    $proc.BeginOutputReadLine()
    $proc.BeginErrorReadLine()

    $global:processes += $proc
    return $proc
}

# Step 3: Frontend build check
Write-Host "==> [3/5] Checking frontend build..." -ForegroundColor Cyan
if (-not (Test-Path "$ProjectRoot\dist\index.html")) {
    Write-Host "    Building frontend (npm run build:vite)..." -ForegroundColor Yellow
    & cmd.exe /c "npm run build:vite"
} else {
    Write-Host "    Frontend bundle ready." -ForegroundColor Green
}

# Step 4: Start Backend Services
Write-Host "==> [4/5] Starting HiFi Async Core Server..." -ForegroundColor Cyan

$serverBin = "$ProjectRoot\target\release\hifi-server.exe"
if (-not (Test-Path $serverBin)) {
    Write-Host "    Building release hifi-server..." -ForegroundColor Yellow
    & cmd.exe /c "cargo build --release --manifest-path hifi-server\Cargo.toml"
}

$serverArgs = if ($Pin) { "--pin $Pin" } else { "" }

if ($Dev) {
    Write-Host "    [DEV MODE] Starting Vite Hot-Reload & Caddy HTTPS Proxy..." -ForegroundColor Magenta
    $env:PORT = "3001"
    $rustProc = Start-MultiplexedProcess -Name "Server" -Command $serverBin -ArgList $serverArgs -WorkDir $ProjectRoot -Color Green
    $viteProc = Start-MultiplexedProcess -Name "Vite" -Command "cmd.exe" -ArgList "/c npx vite --host 127.0.0.1" -WorkDir $ProjectRoot -Color Magenta
    $caddyProc = Start-MultiplexedProcess -Name "Caddy" -Command "caddy" -ArgList "run --config Caddyfile" -WorkDir $CaddyConfigDir -Color Yellow
} else {
    $env:STATIC_DIR = "dist"
    $env:PORT = "3000"
    $rustProc = Start-MultiplexedProcess -Name "Server" -Command $serverBin -ArgList $serverArgs -WorkDir $ProjectRoot -Color Green
}

# Wait for services health check
$ready = $false
$checkPort = if ($Dev) { "3001" } else { "3000" }
for ($i = 0; $i -lt 30; $i++) {
    $resApi = curl.exe -s "http://127.0.0.1:$checkPort/api/status"
    if ($resApi -match "online" -or $resApi -match "status" -or $resApi -match "version") {
        $ready = $true
        break
    }
    Start-Sleep -Milliseconds 250
}

Write-Host ""
if ($ready) {
    Write-Host "============================================================" -ForegroundColor Green
    Write-Host "  ONLINE: HiFi Audio Stream Server is Ready!                " -ForegroundColor Green
    if ($Dev) {
        Write-Host "  Stream URL   : https://localhost:3000/ (Dev Proxy)        " -ForegroundColor Green
    } else {
        Write-Host "  Stream URL   : http://localhost:3000/ (Native Zero-Overhead)" -ForegroundColor Green
    }
    Write-Host "============================================================" -ForegroundColor Green
} else {
    Write-Host "  WARNING: Server taking longer than usual to respond." -ForegroundColor Yellow
}

# Step 5: Launch Native Desktop Broadcaster (Tauri)
if (-not $NoDesktop) {
    $desktopBin = Join-Path $ProjectRoot "target\release\hifi-streamer-desktop-bin.exe"
    if (Test-Path $desktopBin) {
        Write-Host "==> [5/5] Launching Native Desktop Broadcaster (Release Binary with Auto-Stream)..." -ForegroundColor Cyan
        $dArgs = "--autostart"
        if ($Pin) { $dArgs += " --pin $Pin" }
        Start-Process $desktopBin -ArgumentList $dArgs
    } else {
        $tauriDir = Join-Path $ProjectRoot "hifi-streamer-desktop"
        if (Test-Path $tauriDir) {
            Write-Host "==> [5/5] Launching Native Desktop Broadcaster (Dev CLI)..." -ForegroundColor Cyan
            Start-Process "cmd.exe" -ArgumentList "/c npx @tauri-apps/cli dev" -WorkingDirectory $tauriDir
        }
    }
}

Write-Host ""
Write-Host "Press Ctrl+C to cleanly stop all services." -ForegroundColor White
Write-Host ""

try {
    while ($true) { Start-Sleep -Seconds 1 }
}
finally {
    Write-Host ""
    Write-Host "==> Shutting down all services..." -ForegroundColor Cyan
    foreach ($p in $global:processes) {
        if (-not $p.HasExited) {
            taskkill /F /T /PID $p.Id 2>$null | Out-Null
        }
    }
    Kill-Tree "caddy"
    Kill-Tree "hifi-server"
    Kill-Tree "hifi-streamer-desktop"
    Kill-Tree "node"
    Kill-Tree "cargo"
    Write-Host "==> All services cleanly stopped." -ForegroundColor Green
}
