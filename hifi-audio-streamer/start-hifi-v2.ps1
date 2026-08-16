# start-hifi-v2.ps1 (v4 - Studio Edition)
# Native Desktop Bypass Orchestrator
# Boots: Rust Server + Vite Frontend + Caddy HTTPS + Tauri Desktop App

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
Write-Host "=================================================" -ForegroundColor Cyan
Write-Host "  HiFi Audio Streamer v9.0.0 - Studio Edition   " -ForegroundColor Cyan
Write-Host "  Native Desktop Bypass Orchestrator             " -ForegroundColor Cyan
Write-Host "=================================================" -ForegroundColor Cyan
Write-Host ""

Write-Host "==> Stopping previous services..." -ForegroundColor Yellow
Kill-Tree "caddy"
Kill-Tree "node"
Kill-Tree "hifi-server"
Kill-Tree "cargo"
Start-Sleep -Seconds 1

$env:PORT = "3001"
$env:PUBLIC_PORT = "3000"
$env:PUBLIC_SCHEME = "https"
$global:startTime = Get-Date
$global:processes = @()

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
        Add-Content -Path "$env:TEMP\orchestrator.log" -Value "[$scriptName] $line"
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

# Step 1: Build frontend
Write-Host ""
Write-Host "==> [1/5] Building frontend (npm run build:vite)..." -ForegroundColor Cyan
$buildOutput = & cmd.exe /c "cd `"$ProjectRoot`" && npm run build:vite 2>&1"
if ($LASTEXITCODE -ne 0) {
    Write-Host "    WARNING: Vite build had errors. Continuing with existing build." -ForegroundColor Yellow
} else {
    Write-Host "    Frontend built OK." -ForegroundColor Green
}

# Step 2: Rust backend
Write-Host "==> [2/4] Starting Rust signaling server..." -ForegroundColor Cyan
if (-not (Test-Path "target\release\hifi-server.exe")) {
    & cmd.exe /c "cargo build --release --manifest-path hifi-server\Cargo.toml"
}
$rustProc = Start-MultiplexedProcess -Name "Rust" -Command "target\release\hifi-server.exe" -ArgList "" -WorkDir $ProjectRoot -Color Green
Start-Sleep -Seconds 1

# Step 3: Vite dev server
Write-Host "==> [3/4] Starting Vite dev server..." -ForegroundColor Cyan
$viteProc = Start-MultiplexedProcess -Name "Vite" -Command "cmd.exe" -ArgList "/c npx vite --host 127.0.0.1" -WorkDir $ProjectRoot -Color Magenta
Start-Sleep -Seconds 1

# Step 4: Caddy HTTPS proxy
Write-Host "==> [4/4] Starting Caddy HTTPS proxy..." -ForegroundColor Cyan
$caddyProc = Start-MultiplexedProcess -Name "Caddy" -Command "caddy" -ArgList "run --config Caddyfile" -WorkDir $CaddyConfigDir -Color Yellow

Write-Host ""
Write-Host "==> All services booting. Waiting for health check..." -ForegroundColor Cyan

$broadcasterUrl = "https://localhost:$($env:PUBLIC_PORT)/broadcaster.html"
$ready = $false
for ($i = 0; $i -lt 30; $i++) {
    $res    = curl.exe -k -s "https://localhost:$($env:PUBLIC_PORT)/"
    $resApi = curl.exe -k -s "http://127.0.0.1:3001/socket.io/socket.io.js"
    if (($res -match "ok" -or $res -match "Vite" -or $res -match "broadcaster" -or $res -match "html") -and ($resApi -match "function")) {
        $ready = $true
        break
    }
    Start-Sleep -Milliseconds 500
}

Write-Host ""
if ($ready) {
    Write-Host "=================================================" -ForegroundColor Green
    Write-Host "  READY! Lossless Stream Server Online           " -ForegroundColor Green
    Write-Host "  Broadcaster : $broadcasterUrl" -ForegroundColor Green
    Write-Host "  Desktop App : Check Native Desktop Bypass box  " -ForegroundColor Green
    Write-Host "=================================================" -ForegroundColor Green
    
    # Launch Native Desktop Bypass App (Tauri)
    $tauriDir = Join-Path $ProjectRoot "hifi-streamer-desktop"
    if (Test-Path $tauriDir) {
        Write-Host "==> Launching Native Desktop Bypass App (Tauri)..." -ForegroundColor Cyan
        Start-Process "cmd.exe" -ArgumentList "/c npx @tauri-apps/cli dev" -WorkingDirectory $tauriDir
    }
    Start-Process $broadcasterUrl
} else {
    Write-Host "==> Server did not answer in time." -ForegroundColor Yellow
    Write-Host "==> Open manually: $broadcasterUrl" -ForegroundColor Yellow
}

Write-Host ""
Write-Host "Press Ctrl+C to gracefully shutdown all services." -ForegroundColor White
Write-Host ""

try {
    while ($true) { Start-Sleep -Seconds 1 }
}
finally {
    Write-Host ""
    Write-Host "==> Shutting down all services gracefully..." -ForegroundColor Cyan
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
    Write-Host "==> All services stopped." -ForegroundColor Cyan
}
