param(
    [string]$Pin = "52460288",
    [string]$Key = "",
    [ValidateSet("auto", "opus_lowlatency", "int16", "int24", "float32")]
    [string]$Format = "auto",
    [ValidateSet("udp", "tcp")]
    [string]$Transport = "udp",
    [ValidateSet("SMART", "MUSIC", "MOVIE", "GAMING", "COMMUNICATION", "ULTRA_USB")]
    [string]$PhoneMode = "SMART",
    [switch]$Usb,
    [switch]$NoPhone,
    [switch]$NoDesktop,
    [switch]$ServerOnly,
    [switch]$InstallApk,
    [switch]$Rebuild,
    [switch]$Dev
)

$ErrorActionPreference = "Stop"
$ProjectRoot = $PSScriptRoot
Set-Location $ProjectRoot

if ($ServerOnly) {
    $NoPhone = $true
    $NoDesktop = $true
}
if ($Usb) {
    $PhoneMode = "ULTRA_USB"
}

$global:processes = @()
$global:desktopProc = $null
$global:startTime = Get-Date
$exitCode = 0

function Stop-ProcessGroup {
    param([string[]]$ProcessNames)
    foreach ($name in $ProcessNames) {
        Get-Process -Name $name -ErrorAction SilentlyContinue | ForEach-Object {
            try { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue } catch {}
        }
    }
}

function Initialize-ToolchainEnv {
    $tcRoot = if (Test-Path "C:\toolchains\cargo") {
        "C:\toolchains"
    } else {
        Join-Path (Split-Path $ProjectRoot -Parent) ".toolchains"
    }
    $cargoHome = if ($env:CARGO_HOME -and (Test-Path $env:CARGO_HOME)) { $env:CARGO_HOME } else { Join-Path $tcRoot "cargo" }
    $rustupHome = if ($env:RUSTUP_HOME -and (Test-Path $env:RUSTUP_HOME)) { $env:RUSTUP_HOME } else { Join-Path $tcRoot "rustup" }
    if (Test-Path $cargoHome) { $env:CARGO_HOME = $cargoHome }
    if (Test-Path $rustupHome) { $env:RUSTUP_HOME = $rustupHome }

    $extraBins = @(
        (Join-Path $cargoHome "bin"),
        "C:\msys64\ucrt64\bin"
    )
    foreach ($binDir in $extraBins) {
        if ((Test-Path $binDir) -and ($env:PATH -notlike "*$binDir*")) {
            $env:PATH = "$binDir;$env:PATH"
        }
    }
}

function Resolve-AdbPath {
    $cmd = Get-Command adb -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }

    $candidates = @()
    $localProps = Join-Path $ProjectRoot "native-receiver\local.properties"
    if (Test-Path $localProps) {
        foreach ($line in Get-Content $localProps -ErrorAction SilentlyContinue) {
            if ($line -match '^\s*sdk\.dir\s*=\s*(.+)$') {
                $sdkDir = $matches[1].Trim().Replace('\\', '\').Replace('\:', ':')
                $candidates += (Join-Path $sdkDir "platform-tools\adb.exe")
            }
        }
    }
    if ($env:ANDROID_HOME) { $candidates += (Join-Path $env:ANDROID_HOME "platform-tools\adb.exe") }
    if ($env:ANDROID_SDK_ROOT) { $candidates += (Join-Path $env:ANDROID_SDK_ROOT "platform-tools\adb.exe") }
    $candidates += "C:\android_sdk\platform-tools\adb.exe"
    $candidates += "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe"

    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path $candidate)) { return $candidate }
    }
    return $null
}

function Get-ActiveLanIp {
    try {
        $configs = Get-NetIPConfiguration -ErrorAction Stop | Where-Object {
            $_.IPv4DefaultGateway -and
            $_.NetAdapter.Status -eq "Up" -and
            $_.InterfaceAlias -notmatch "vEthernet|WSL|Loopback|Virtual|TAP|TUN|Tailscale|ZeroTier"
        }
        $preferred = $configs | Sort-Object {
            if ($_.InterfaceAlias -match "Wi-Fi|WLAN|Ethernet") { 0 } else { 1 }
        } | Select-Object -First 1
        if ($preferred -and $preferred.IPv4Address) {
            return $preferred.IPv4Address[0].IPAddress
        }
    } catch {}

    try {
        $addrs = [System.Net.Dns]::GetHostAddresses([System.Net.Dns]::GetHostName()) | Where-Object {
            $_.AddressFamily -eq [System.Net.Sockets.AddressFamily]::InterNetwork -and
            $_.IPAddressToString -notlike "127.*" -and
            $_.IPAddressToString -notlike "169.254.*"
        }
        if ($addrs) { return ($addrs | Select-Object -First 1).IPAddressToString }
    } catch {}

    return "127.0.0.1"
}

function Parse-AdbDevices {
    param([string]$AdbPath)
    $list = @()
    $raw = & $AdbPath devices -l 2>$null
    foreach ($line in ($raw -split "`r?`n")) {
        if ($line -match '^(\S+)\s+(device|unauthorized|offline)\b(.*)$') {
            $id = $matches[1]
            $state = $matches[2]
            $meta = $matches[3]
            if ($id -eq "List") { continue }
            $model = if ($meta -match 'model:(\S+)') { $matches[1] } else { $id }
            $list += [PSCustomObject]@{
                Id         = $id
                State      = $state
                Model      = $model
                IsWireless = ($id -match '^\d{1,3}(\.\d{1,3}){3}:\d+$')
            }
        }
    }
    return $list
}

function Get-TargetPhones {
    param([string]$AdbPath)
    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $initial = Parse-AdbDevices -AdbPath $AdbPath
    $onlineUsbSerials = @{}
    foreach ($dev in $initial | Where-Object { $_.State -eq "device" -and -not $_.IsWireless }) {
        $onlineUsbSerials[$dev.Id] = $true
    }

    # Auto-connect wireless ADB mDNS targets whose hardware serial isn't already online over USB
    if (-not $Usb) {
        $mdnsRaw = ""
        for ($attempt = 0; $attempt -lt 6; $attempt++) {
            $mdnsRaw = & $AdbPath mdns services 2>$null
            $hasExtra = $false
            foreach ($line in ($mdnsRaw -split "`r?`n")) {
                if ($line -match '^adb-([A-Za-z0-9_]+)-[^\t\s]+.*\s+(\d{1,3}(?:\.\d{1,3}){3}:\d+)\s*$') {
                    if (-not $onlineUsbSerials.ContainsKey($matches[1])) {
                        $hasExtra = $true
                        break
                    }
                }
            }
            if ($hasExtra -or ($attempt -ge 3 -and ($mdnsRaw | Out-String) -match '_adb-tls-connect')) { break }
            Start-Sleep -Milliseconds 500
        }
        foreach ($line in ($mdnsRaw -split "`r?`n")) {
            if ($line -match '^adb-([A-Za-z0-9_]+)-[^\t\s]+.*\s+(\d{1,3}(?:\.\d{1,3}){3}:\d+)\s*$') {
                $serialHint = $matches[1]
                $endpoint = $matches[2]
                if (-not $onlineUsbSerials.ContainsKey($serialHint)) {
                    & $AdbPath connect $endpoint 2>$null | Out-Null
                }
            }
        }
    }

    $allDevices = Parse-AdbDevices -AdbPath $AdbPath
    foreach ($bad in $allDevices | Where-Object { $_.State -ne "device" }) {
        Write-Host "  [ADB] $($bad.Id) ($($bad.Model)) state is $($bad.State) - skipped" -ForegroundColor Yellow
    }

    $seenHardwareSerials = @{}
    $targets = @()
    # Prefer USB transport first when deduplicating dual USB+Wi-Fi ADB sessions
    $ordered = $allDevices | Where-Object { $_.State -eq "device" } | Sort-Object { if ($_.IsWireless) { 1 } else { 0 } }
    foreach ($dev in $ordered) {
        $hwSerial = (& $AdbPath -s $dev.Id shell getprop ro.serialno 2>$null | Out-String).Trim()
        if (-not $hwSerial) { $hwSerial = $dev.Id }
        if ($seenHardwareSerials.ContainsKey($hwSerial)) { continue }
        $seenHardwareSerials[$hwSerial] = $true
        $targets += [PSCustomObject]@{
            Id         = $dev.Id
            HwSerial   = $hwSerial
            Model      = $dev.Model
            IsWireless = $dev.IsWireless
        }
    }
    return $targets
    } finally {
        $ErrorActionPreference = $prevPref
    }
}

function Start-PhoneReceivers {
    param(
        [string]$LanIp,
        [string]$TargetPin,
        [string]$TargetKey,
        [string]$Mode,
        [bool]$UseUsb,
        [bool]$ShouldInstallApk
    )

    $adbPath = Resolve-AdbPath
    if (-not $adbPath) {
        Write-Host "  [ADB] Platform-tools not found. Skipping Android auto-launch." -ForegroundColor DarkGray
        return
    }

    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        & $adbPath start-server 2>$null | Out-Null
        $phones = Get-TargetPhones -AdbPath $adbPath
    if ($phones.Count -eq 0) {
        Write-Host "  [ADB] No online Android devices detected." -ForegroundColor DarkGray
        return
    }

    $apkCandidates = @(
        (Join-Path $ProjectRoot "HiFi-Receive-Android-arm64-v8a.apk"),
        (Join-Path $ProjectRoot "HiFi-Receive-Android-universal.apk"),
        (Join-Path $ProjectRoot "native-receiver\app\build\outputs\apk\debug\app-arm64-v8a-debug.apk")
    )
    $apkPath = $apkCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
    $targetIp = if ($UseUsb) { "127.0.0.1" } else { $LanIp }
    $modeLabel = if ($UseUsb) { "USB ($targetIp, ULTRA_USB)" } else { "Wi-Fi ($targetIp, $Mode)" }
    Write-Host "  [ADB] Found $($phones.Count) phone(s) -> connecting via $modeLabel" -ForegroundColor Green

    foreach ($phone in $phones) {
        $id = $phone.Id
        $tag = "$($phone.Model) [$id]"
        if ($ShouldInstallApk) {
            if (Test-Path $apkPath) {
                Write-Host "    -> Installing APK on $tag..." -ForegroundColor Cyan
                & $adbPath -s $id install -r -d $apkPath 2>$null | Out-Null
                if ($LASTEXITCODE -ne 0) {
                    Write-Host "    ! Install reported mismatch on $tag; retrying clean uninstall+install..." -ForegroundColor Yellow
                    & $adbPath -s $id uninstall com.example.hifireceive 2>$null | Out-Null
                    & $adbPath -s $id install -d $apkPath 2>$null | Out-Null
                }
            } else {
                Write-Host "    ! APK not found at $apkPath (skipping install)" -ForegroundColor Yellow
            }
        }

        & $adbPath -s $id shell pm grant com.example.hifireceive android.permission.POST_NOTIFICATIONS 2>$null | Out-Null
        & $adbPath -s $id shell appops set com.example.hifireceive ACCESS_LOCAL_NETWORK allow 2>$null | Out-Null

        if ($UseUsb) {
            & $adbPath -s $id forward tcp:41234 tcp:41234 2>$null | Out-Null
            & $adbPath -s $id reverse tcp:3000 tcp:3000 2>$null | Out-Null
            & $adbPath -s $id reverse tcp:3001 tcp:3001 2>$null | Out-Null
        } else {
            & $adbPath -s $id forward --remove tcp:41234 2>$null | Out-Null
        }

        $amArgs = @(
            "-s", $id, "shell", "am", "start",
            "-n", "com.example.hifireceive/.MainActivity",
            "-e", "TARGET_IP", $targetIp,
            "-e", "TARGET_PIN", $TargetPin,
            "-e", "TARGET_MODE", $Mode
        )
        if ($TargetKey) {
            $amArgs += @("-e", "TARGET_KEY", $TargetKey)
        }

        & $adbPath -s $id shell am force-stop com.example.hifireceive 2>$null | Out-Null
        & $adbPath @amArgs 2>$null | Out-Null
        if ($LASTEXITCODE -eq 0) {
            Write-Host "    + Launched HiFiReceive on $tag" -ForegroundColor Green
        } else {
            Write-Host "    ! Failed to launch HiFiReceive on $tag" -ForegroundColor Red
        }
    }
    } finally {
        $ErrorActionPreference = $prevPref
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

    $outHandler = {
        $line = $EventArgs.Data
        if ($null -eq $line) { return }
        if ($line -match "^\s*warning:" -or $line -match "^\s+-->" -or ($line -match "^\s+\|" -and $line -notmatch "INFO")) { return }
        if ($line.Trim() -ne "") {
            $meta = $Event.MessageData
            if (-not [Console]::IsOutputRedirected) {
                try {
                    [Console]::ForegroundColor = $meta.Color
                    [Console]::Write("[$($meta.Name)] ")
                    [Console]::ResetColor()
                } catch {
                    [Console]::Write("[$($meta.Name)] ")
                }
                [Console]::WriteLine($line)
            } else {
                [Console]::WriteLine("[$($meta.Name)] $line")
            }
        }
    }

    Register-ObjectEvent -InputObject $proc -EventName OutputDataReceived -Action $outHandler -MessageData @{ Name = $Name; Color = $Color } | Out-Null
    Register-ObjectEvent -InputObject $proc -EventName ErrorDataReceived  -Action $outHandler -MessageData @{ Name = $Name; Color = "DarkGray" } | Out-Null

    $proc.Start() | Out-Null
    $proc.BeginOutputReadLine()
    $proc.BeginErrorReadLine()

    $global:processes += $proc
    return $proc
}

$lanIp = Get-ActiveLanIp

Write-Host ""
Write-Host "==========================================================" -ForegroundColor White
Write-Host "  HI-FI AUDIO STREAMER  |  LAN IP: $lanIp  |  PIN: $Pin" -ForegroundColor Cyan
Write-Host "==========================================================" -ForegroundColor White

try {
    Initialize-ToolchainEnv

    Write-Host "==> [1/4] Stopping stale server/desktop instances..." -ForegroundColor Cyan
    Stop-ProcessGroup @("hifi-streamer-desktop-bin", "hifi-streamer-desktop", "hifi-server", "caddy", "node", "cargo")
    Start-Sleep -Milliseconds 400

    Write-Host "==> [2/4] Checking binaries & frontend build..." -ForegroundColor Cyan
    if (-not (Test-Path "$ProjectRoot\dist\index.html") -or $Rebuild) {
        Write-Host "    Building frontend (npm run build:vite)..." -ForegroundColor Yellow
        & cmd.exe /c "npm run build:vite"
        if ($LASTEXITCODE -ne 0) { throw "Frontend Vite build failed." }
    }

    $serverBin = if (Test-Path "$ProjectRoot\hifi-server.exe") { "$ProjectRoot\hifi-server.exe" } else { "$ProjectRoot\target\release\hifi-server.exe" }
    $desktopBin = if (Test-Path "$ProjectRoot\hifi-streamer-desktop-bin.exe") { "$ProjectRoot\hifi-streamer-desktop-bin.exe" } else { "$ProjectRoot\target\release\hifi-streamer-desktop-bin.exe" }
    if ((-not $Dev) -and ($Rebuild -or (-not (Test-Path $serverBin)) -or ((-not $NoDesktop) -and (-not (Test-Path $desktopBin))))) {
        Write-Host "    Building release binaries with cargo (--offline)..." -ForegroundColor Yellow
        & cargo build --release --offline -p hifi-server
        if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed (hifi-server)." }
        if (-not $NoDesktop) {
            & cargo build --release --offline -p hifi-streamer-desktop --bin hifi-streamer-desktop-bin
            if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed (hifi-streamer-desktop-bin)." }
        }
    }

    Write-Host "==> [3/4] Starting Hi-Fi Server (HTTP :3000 + UDP :41234)..." -ForegroundColor Cyan
    $serverArgs = "--pin $Pin"
    if ($Dev -or -not (Test-Path $serverBin)) {
        $serverProc = Start-MultiplexedProcess -Name "Server" -Command "cargo" -ArgList "run --release --offline -p hifi-server -- $serverArgs" -WorkDir $ProjectRoot -Color "Yellow"
    } else {
        $serverProc = Start-MultiplexedProcess -Name "Server" -Command $serverBin -ArgList $serverArgs -WorkDir $ProjectRoot -Color "Yellow"
    }

    $ready = $false
    for ($i = 0; $i -lt 40; $i++) {
        Start-Sleep -Milliseconds 250
        if ($serverProc.HasExited) { throw "hifi-server exited unexpectedly during startup." }
        try {
            $resp = Invoke-RestMethod -Uri "http://127.0.0.1:3000/api/status" -TimeoutSec 1 -ErrorAction Stop
            if ($resp.status -eq "ok") {
                $ready = $true
                break
            }
        } catch {}
    }
    if (-not $ready) {
        Write-Host "  ! Server did not respond to /api/status within 10s, continuing anyway." -ForegroundColor Yellow
    } else {
        Write-Host "  [OK] Server healthy on http://${lanIp}:3000 (UDP 41234)" -ForegroundColor Green
    }

    if (-not $NoDesktop) {
        Write-Host "==> [4/4] Launching Native Desktop Broadcaster (--format $Format --transport $Transport)..." -ForegroundColor Cyan
        $dArgs = "--autostart --pin $Pin --format $Format --transport $Transport"
        $global:desktopProc = Start-Process -FilePath $desktopBin -ArgumentList $dArgs -WorkingDirectory $ProjectRoot -PassThru
        Start-Sleep -Milliseconds 700
    } else {
        Write-Host "==> [4/4] Desktop Broadcaster skipped (-NoDesktop)." -ForegroundColor DarkGray
    }

    if (-not $NoPhone) {
        Start-PhoneReceivers -LanIp $lanIp -TargetPin $Pin -TargetKey $Key -Mode $PhoneMode -UseUsb ([bool]$Usb) -ShouldInstallApk ([bool]$InstallApk)
    } else {
        Write-Host "  [ADB] Phone auto-launch skipped (-NoPhone)." -ForegroundColor DarkGray
    }

    Write-Host ""
    Write-Host "Streaming stack running! Press Ctrl+C to stop server & broadcaster." -ForegroundColor White
    while (-not $serverProc.HasExited) {
        Start-Sleep -Milliseconds 500
    }
} catch {
    Write-Host "ERROR: $_" -ForegroundColor Red
    $exitCode = 1
} finally {
    Write-Host "`nCleaning up Hi-Fi Audio Streamer processes..." -ForegroundColor Yellow
    if ($global:desktopProc -and -not $global:desktopProc.HasExited) {
        try { Stop-Process -Id $global:desktopProc.Id -Force -ErrorAction SilentlyContinue } catch {}
    }
    foreach ($p in $global:processes) {
        if ($p -and -not $p.HasExited) {
            try { $p.Kill() } catch {}
        }
    }
    Stop-ProcessGroup @("hifi-streamer-desktop-bin", "hifi-streamer-desktop", "hifi-server", "caddy")
}
exit $exitCode
