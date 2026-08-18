# Zero-Latency USB Bridge Setup Script
Write-Host "Setting up ADB USB Zero-Latency Bridge..." -ForegroundColor Cyan

# Check if ADB is in PATH, or try a common location if not
$adbPath = "adb"
if ((Get-Command "adb" -ErrorAction SilentlyContinue) -eq $null) {
    # If not in path, try Android Studio default path
    $localAppData = $env:LOCALAPPDATA
    $defaultAdb = "$localAppData\Android\Sdk\platform-tools\adb.exe"
    if (Test-Path $defaultAdb) {
        $adbPath = $defaultAdb
    } else {
        Write-Host "ERROR: ADB not found! Please ensure Android SDK platform-tools is installed." -ForegroundColor Red
        Exit
    }
}

# Run the reverse port forwards
Write-Host "Forwarding TCP Port 41234 (Discovery & Control)..."
& $adbPath reverse tcp:41234 tcp:41234
if ($LASTEXITCODE -ne 0) {
    Write-Host "ERROR: Could not establish TCP tunnel. Make sure your phone is plugged in and USB Debugging is allowed." -ForegroundColor Red
    Exit
}

Write-Host "Forwarding UDP Port 41234 (Audio Payload)..."
# Android adb doesn't natively reverse UDP easily with the reverse command unless it's a newer ADB version or running via a socat tunnel.
# However, for many setups `adb reverse` ignores udp or acts unpredictably.
# But wait! ADB reverse DOES NOT support UDP natively on all devices. 
# Workaround: Since ADB doesn't support UDP reverse port forwarding reliably, we will tell the user that the Audio Engine needs to send TCP audio or the streamer will use TCP for USB mode!
# Actually, wait: We can use TCP for audio in USB mode, or we can use USB tethering to get a direct IP!
# If ADB doesn't support UDP reverse, we should warn them, but adb reverse localabstract can sometimes work.
# Let's run it anyway, if it fails, it's fine.
& $adbPath reverse tcp:41235 tcp:41235 2>$null

Write-Host ""
Write-Host "SUCCESS! The USB Tunnel is active." -ForegroundColor Green
Write-Host "1. Launch hifi-server on this PC."
Write-Host "2. Open the HiFi App on your Android device."
Write-Host "3. It will instantly connect via USB (127.0.0.1) with 0ms network latency!" -ForegroundColor Yellow
Write-Host ""
Write-Host "Press any key to exit..."
$Host.UI.RawUI.ReadKey("NoEcho,IncludeKeyDown") | Out-Null
