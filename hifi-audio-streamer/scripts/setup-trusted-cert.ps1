# 🎧 HiFi Audio Streamer - Trusted Local CA & TLS Certificate Generator
# Generates valid, trusted TLS certificates for localhost and local LAN IPs,
# eliminating browser self-signed warnings and enabling WebTransport & SharedArrayBuffer.

param(
    [string]$LanIp = ""
)

Write-Host "═══════════════════════════════════════════════════════════════" -ForegroundColor Cyan
Write-Host " 🔐 HiFi Audio Streamer — Trusted TLS Certificate Generator" -ForegroundColor Cyan
Write-Host "═══════════════════════════════════════════════════════════════" -ForegroundColor Cyan

# Detect local IP if not passed
if (-not $LanIp) {
    try {
        $LanIp = (Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.InterfaceAlias -notmatch "Loopback|vEthernet|Virtual" -and $_.IPAddress -notmatch "^169\.254\." } | Select-Object -First 1).IPAddress
    } catch {
        $LanIp = "127.0.0.1"
    }
}

Write-Host "Detected Primary LAN IP: $LanIp" -ForegroundColor Green

# Check if mkcert is available
$hasMkcert = (Get-Command mkcert -ErrorAction SilentlyContinue)

if ($hasMkcert) {
    Write-Host "✔ Found mkcert utility. Installing local root CA..." -ForegroundColor Green
    & mkcert -install
    Write-Host "Generating trusted certs for localhost, 127.0.0.1, and $LanIp..." -ForegroundColor Yellow
    & mkcert -cert-file cert.pem -key-file key.pem localhost 127.0.0.1 "::1" $LanIp "*.local"
    Write-Host "✔ Successfully created trusted cert.pem and key.pem via mkcert!" -ForegroundColor Green
} else {
    Write-Host "mkcert not found in PATH. Using OpenSSL with Subject Alternative Names (SAN)..." -ForegroundColor Yellow
    
    $sanConfig = @"
[req]
distinguished_name = req_distinguished_name
x509_extensions = v3_req
prompt = no

[req_distinguished_name]
C = US
ST = Audio
L = Studio
O = HiFi Streamer
CN = localhost

[v3_req]
keyUsage = critical, digitalSignature, keyEncipherment
extendedKeyUsage = serverAuth
subjectAltName = @alt_names

[alt_names]
DNS.1 = localhost
DNS.2 = *.local
IP.1 = 127.0.0.1
IP.2 = ::1
IP.3 = $LanIp
"@

    $sanConfigFile = "$env:TEMP\hifi_san.cnf"
    Set-Content -Path $sanConfigFile -Value $sanConfig

    try {
        & openssl req -x509 -newkey rsa:2048 -keyout key.pem -out cert.pem -days 3650 -nodes -config $sanConfigFile
        Write-Host "✔ Successfully generated SAN-enabled cert.pem and key.pem using OpenSSL!" -ForegroundColor Green
        Write-Host "ℹ️ Tip: Install 'mkcert' (winget install FiloSottile.mkcert) for 100% warning-free certificates in Chrome & Android." -ForegroundColor DarkCyan
    } catch {
        Write-Error "Failed to generate certificates. Please ensure OpenSSL or mkcert is installed."
    } finally {
        if (Test-Path $sanConfigFile) { Remove-Item $sanConfigFile -Force }
    }
}

Write-Host "`n🎉 Setup Complete! You can now start the server with: powershell -ExecutionPolicy Bypass -File .\start-hifi-v2.ps1" -ForegroundColor Cyan
