# start-hifi-v2.ps1  (v3 - Ultimate Orchestrator)
# Professional Process Multiplexer & Orchestrator

$ProjectRoot = $PSScriptRoot
$CaddyConfigDir = $PSScriptRoot

function Kill-Tree($procName) {
    $existing = Get-Process -Name $procName -ErrorAction SilentlyContinue
    if ($existing) {
        Write-Host "==> Found existing $procName, stopping it..." -ForegroundColor Yellow
        foreach ($p in $existing) {
            taskkill /F /T /PID $p.Id > $null 2>&1
        }
    }
}

Kill-Tree "caddy"
Kill-Tree "node"
Kill-Tree "hifi-server"
Kill-Tree "cargo"

$env:PORT = "3001"
$env:PUBLIC_PORT = "3000"
$env:PUBLIC_SCHEME = "https"
$global:startTime = Get-Date

Write-Host "=============================================" -ForegroundColor Cyan
Write-Host "  HiFi Audio Streamer - Ultimate Orchestrator" -ForegroundColor Cyan
Write-Host "=============================================" -ForegroundColor Cyan
Write-Host ""

$global:processes = @()

function Start-MultiplexedProcess {
    param([string]$Name, [string]$Command, [string]$ArgList, [string]$WorkDir, [ConsoleColor]$Color)
    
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

    $outHandler = {
        $line = $EventArgs.Data
        if ($null -ne $line) {
            Add-Content -Path "$env:TEMP\orchestrator.log" -Value "[$Name] $line"
        }
        $uptime = (Get-Date) - $global:startTime
        if ($Name -eq "Caddy" -and $uptime.TotalSeconds -lt 3 -and $line -match "connection refused") {
            return
        }
        if ($line) {
            [Console]::ForegroundColor = $Event.MessageData
            [Console]::Write("[$($Name)] ")
            [Console]::ResetColor()
            [Console]::WriteLine($line)
        }
    }

    Register-ObjectEvent -InputObject $proc -EventName OutputDataReceived -Action $outHandler -MessageData $Color > $null
    Register-ObjectEvent -InputObject $proc -EventName ErrorDataReceived -Action $outHandler -MessageData "Red" > $null

    $proc.Start() | Out-Null
    $proc.BeginOutputReadLine()
    $proc.BeginErrorReadLine()

    $global:processes += $proc
    return $proc
}

$rustProc = Start-MultiplexedProcess -Name "Rust" -Command "cargo" -ArgList "run --release --manifest-path hifi-server\Cargo.toml" -WorkDir $ProjectRoot -Color "Green"
Start-Sleep -Seconds 3

# Use cmd.exe /c to run npx to avoid node resolution issues on raw ProcessStartInfo
$viteProc = Start-MultiplexedProcess -Name "Vite" -Command "cmd.exe" -ArgList "/c npx vite --host 127.0.0.1" -WorkDir $ProjectRoot -Color "Magenta"
Start-Sleep -Seconds 2

$caddyProc = Start-MultiplexedProcess -Name "Caddy" -Command "caddy" -ArgList "run --config Caddyfile" -WorkDir $CaddyConfigDir -Color "Yellow"

Write-Host "==> Services booting. Waiting for Caddy & Server health check..." -ForegroundColor Cyan

$broadcasterUrl = "https://localhost:$($env:PUBLIC_PORT)/broadcaster.html"
$ready = $false
for ($i = 0; $i -lt 120; $i++) {
    $res = curl.exe -k -s "https://localhost:$($env:PUBLIC_PORT)/"
    $resApi = curl.exe -k -s "http://127.0.0.1:3001/socket.io/socket.io.js"
    if (($res -match "ok" -or $res -match "Vite" -or $res -match "broadcaster") -and ($resApi -match "function")) {
        $ready = $true
        break
    }
    Start-Sleep -Seconds 1
}

if ($ready) {
    Write-Host "==> READY! Opening Broadcaster (100% Bit-Perfect) in browser..." -ForegroundColor Cyan
    Start-Process $broadcasterUrl
} else {
    Write-Host "==> Server did not answer in time; open manually: $broadcasterUrl" -ForegroundColor Yellow
}

Write-Host "Press Ctrl+C to gracefully shutdown all services." -ForegroundColor White

try {
    while ($true) { Start-Sleep -Seconds 1 }
}
finally {
    Write-Host "`n==> Shutting down orchestrator gracefully..." -ForegroundColor Cyan
    foreach ($p in $global:processes) {
        if (-not $p.HasExited) {
            taskkill /F /T /PID $p.Id > $null 2>&1
        }
    }
    Kill-Tree "hifi-server"
    Kill-Tree "node"
    Kill-Tree "caddy"
}


