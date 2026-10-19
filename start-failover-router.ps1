# Start the Auto-Failover Router for Claude Code
$scriptPath = Join-Path $PSScriptRoot "failover_proxy.cjs"
Write-Host "Starting Claude Code Auto-Failover Router on http://127.0.0.1:5055..." -ForegroundColor Cyan
node $scriptPath
