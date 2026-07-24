import { spawn, execSync, exec } from 'child_process';
import http from 'http';
import https from 'https';
import os from 'os';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const projectRoot = path.resolve(__dirname, '..');

const isCheckOnly = process.argv.includes('--check-only');

console.log('🚀 HiFi Streamer v7.0.0 Orchestration Launcher');
console.log('----------------------------------------------');

// Pre-flight check function
function runPreflightChecks() {
  const checks = [];
  
  // 1. Node version check
  const nodeVersion = process.version;
  const major = parseInt(nodeVersion.replace('v', '').split('.')[0], 10);
  if (major >= 22) {
    checks.push({ name: 'Node.js Version', status: 'PASS', details: nodeVersion });
  } else {
    checks.push({ name: 'Node.js Version', status: 'WARN', details: `${nodeVersion} (Recommended >= v22.0.0)` });
  }

  // 2. Cargo check
  try {
    const cargoVersion = execSync('cargo --version', { stdio: 'pipe' }).toString().trim();
    checks.push({ name: 'Rust Cargo', status: 'PASS', details: cargoVersion });
  } catch (err) {
    checks.push({ name: 'Rust Cargo', status: 'FAIL', details: 'cargo executable not found in PATH' });
  }

  // 3. Caddy check
  try {
    const caddyVersion = execSync('caddy version', { stdio: 'pipe' }).toString().trim();
    checks.push({ name: 'Caddy Proxy', status: 'PASS', details: caddyVersion });
  } catch (err) {
    checks.push({ name: 'Caddy Proxy', status: 'WARN', details: 'caddy not found (will run Rust server directly)' });
  }

  console.log('📋 Pre-Flight Health Checklist:');
  checks.forEach((c) => {
    const badge = c.status === 'PASS' ? '✅ [PASS]' : c.status === 'WARN' ? '⚠️ [WARN]' : '❌ [FAIL]';
    console.log(`  ${badge} ${c.name.padEnd(20)}: ${c.details}`);
  });
  console.log('----------------------------------------------');
  return checks;
}

const checks = runPreflightChecks();

if (isCheckOnly) {
  console.log('✅ Pre-flight check complete.');
  process.exit(0);
}

// Helper to kill process by name safely across platforms
function killProcesses(procNames) {
  const isWin = os.platform() === 'win32';
  for (const name of procNames) {
    try {
      if (isWin) {
        execSync(`taskkill /F /T /IM ${name}.exe`, { stdio: 'ignore' });
      } else {
        execSync(`pkill -f ${name}`, { stdio: 'ignore' });
      }
    } catch (_) {
      // Ignore errors if process wasn't running
    }
  }
}

console.log('🧹 Cleaning up leftover server/caddy processes...');
killProcesses(['hifi-server', 'caddy']);

const env = {
  ...process.env,
  PORT: '3001',
  PUBLIC_PORT: '3000',
  PUBLIC_SCHEME: 'https',
};

console.log('⚡ Starting Rust hifi-server on internal port 3001...');

const cargoProc = spawn('cargo', ['run', '--release', '--manifest-path', 'hifi-server/Cargo.toml'], {
  cwd: projectRoot,
  env,
  stdio: 'inherit',
  shell: true,
});

let caddyProc = null;
const hasCaddy = checks.find((c) => c.name === 'Caddy Proxy')?.status === 'PASS';

if (hasCaddy) {
  console.log('🔒 Starting Caddy HTTPS Reverse Proxy on port 3000...');
  caddyProc = spawn('caddy', ['run', '--config', 'Caddyfile'], {
    cwd: projectRoot,
    env,
    stdio: 'inherit',
    shell: true,
  });
}

function cleanup() {
  console.log('\n🛑 Shutting down HiFi Streamer...');
  if (cargoProc) cargoProc.kill();
  if (caddyProc) caddyProc.kill();
  killProcesses(['hifi-server', 'caddy', 'cargo']);
  process.exit(0);
}

process.on('SIGINT', cleanup);
process.on('SIGTERM', cleanup);

// Poll server readiness
const checkUrl = hasCaddy ? 'https://localhost:3000/api/status' : 'http://localhost:3001/api/status';
const targetUrl = hasCaddy ? 'https://localhost:3000/broadcaster.html' : 'http://localhost:3001/broadcaster.html';

console.log(`⏳ Polling server readiness at ${checkUrl}...`);

let attempts = 0;
const interval = setInterval(() => {
  attempts++;
  const client = checkUrl.startsWith('https') ? https : http;

  const req = client.get(checkUrl, { rejectUnauthorized: false }, (res) => {
    let body = '';
    res.on('data', (chunk) => (body += chunk));
    res.on('end', () => {
      if (body.includes('ok') || res.statusCode === 200) {
        clearInterval(interval);
        console.log(`\n🎉 Server is LIVE! Opening Broadcaster Studio: ${targetUrl}`);
        openBrowser(targetUrl);
      }
    });
  });

  req.on('error', () => {
    if (attempts >= 60) {
      clearInterval(interval);
      console.log(`⚠️ Server poll timeout. Please manually navigate to: ${targetUrl}`);
    }
  });
  req.end();
}, 1000);

function openBrowser(url) {
  const startCmd =
    os.platform() === 'win32'
      ? `start "" "${url}"`
      : os.platform() === 'darwin'
      ? `open "${url}"`
      : `xdg-open "${url}"`;
  exec(startCmd);
}
