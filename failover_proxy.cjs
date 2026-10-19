const http = require('http');
const https = require('https');
const fs = require('fs');
const path = require('path');

const PORT = 5055;
const KEYS_FILE = path.join(__dirname, 'provider_keys.json');
const METRICS_FILE = path.join(__dirname, 'proxy_metrics.json');
const LOG_FILE = path.join(__dirname, 'proxy.log');

// Compact detect: >200KB body = likely compaction or huge context
const COMPACT_BODY_BYTES = 200 * 1024;
// Initial connection timeout (how long we wait for upstream to START responding)
const CONNECT_TIMEOUT_MS = 60_000;   // 60s to get first byte
// Stream keepalive: disabled — we never kill a live stream mid-flight
// (Node's socket timeout is reset on each data chunk automatically)

// ============================================================
// LOGGING
// ============================================================
const logStream = fs.createWriteStream(LOG_FILE, { flags: 'a' });
function log(level, msg) {
  const line = `[${new Date().toISOString()}] [${level}] ${msg}`;
  console.log(line);
  logStream.write(line + '\n');
}

process.on('uncaughtException', (err) => log('FATAL', `Uncaught: ${err.message}\n${err.stack}`));
process.on('unhandledRejection', (reason) => log('FATAL', `Unhandled: ${reason}`));

// ============================================================
// CIRCUIT BREAKER
// ============================================================
const CIRCUIT = {};
const CB_THRESHOLD = 3;
const CB_RESET_MS  = 30_000;
// Only these status codes on /v1/messages paths trip the circuit breaker
const CB_TRIP_CODES = new Set([401, 403, 429, 500, 502, 503, 524]);

function circuitKey(t) { return `${t.providerName}::${t.apiKey.slice(-8)}`; }

function isCircuitOpen(t) {
  const cb = CIRCUIT[circuitKey(t)];
  if (!cb) return false;
  if (cb.openUntil && Date.now() < cb.openUntil) return true;
  if (cb.openUntil && Date.now() >= cb.openUntil) { cb.failures = 0; cb.openUntil = null; }
  return false;
}
function recordFailure(t) {
  const k = circuitKey(t);
  if (!CIRCUIT[k]) CIRCUIT[k] = { failures: 0, openUntil: null };
  CIRCUIT[k].failures++;
  if (CIRCUIT[k].failures >= CB_THRESHOLD) {
    CIRCUIT[k].openUntil = Date.now() + CB_RESET_MS;
    log('CIRCUIT', `🔴 Circuit OPEN: ${t.name} — 30s cooldown`);
  }
}
function recordSuccess(t) { CIRCUIT[circuitKey(t)] = { failures: 0, openUntil: null }; }

// ============================================================
// METRICS
// ============================================================
const METRICS = { totalRequests: 0, totalSucceeded: 0, totalFailed: 0, totalFailovers: 0, perProvider: {}, startTime: Date.now() };
function mHit(name, field) {
  if (!METRICS.perProvider[name]) METRICS.perProvider[name] = { requests: 0, successes: 0, failures: 0, totalMs: 0 };
  METRICS.perProvider[name][field]++;
}
setInterval(() => { try { fs.writeFileSync(METRICS_FILE, JSON.stringify(METRICS, null, 2)); } catch(e) {} }, 10_000);

// ============================================================
// HEALTH CHECK (every 60s)
// ============================================================
const HEALTH = {};
async function healthCheck(t) {
  return new Promise(resolve => {
    const u = new URL(t.baseUrl);
    const start = Date.now();
    const req = https.request({
      agent: getAgent(t.baseUrl),
      hostname: u.hostname, port: u.port || 443,
      path: '/v1/models', method: 'GET',
      headers: { 'authorization': `Bearer ${t.apiKey}`, 'x-api-key': t.apiKey },
      timeout: 10_000
    }, res => {
      HEALTH[circuitKey(t)] = { healthy: res.statusCode < 500, latencyMs: Date.now() - start, lastCheck: Date.now() };
      res.resume(); resolve();
    });
    req.on('error', () => { HEALTH[circuitKey(t)] = { healthy: false, latencyMs: 9999, lastCheck: Date.now() }; resolve(); });
    req.on('timeout', () => { req.destroy(); resolve(); });
    req.end();
  });
}
async function runHealthChecks() {
  const targets = getTargets();
  await Promise.all(targets.map(t => healthCheck(t)));
  const h = targets.filter(t => (HEALTH[circuitKey(t)] || {}).healthy).map(t => t.name);
  const d = targets.filter(t => !(HEALTH[circuitKey(t)] || {}).healthy).map(t => t.name);
  log('HEALTH', `✅ Healthy: [${h.join(', ')}] | ❌ Dead: [${d.join(', ')}]`);
}
setInterval(runHealthChecks, 60_000);

// ============================================================
// HTTPS KEEP-ALIVE AGENT POOL
// ============================================================
const agentPool = {};
function getAgent(baseUrl) {
  if (!agentPool[baseUrl]) {
    agentPool[baseUrl] = new https.Agent({
      keepAlive: true, keepAliveMsecs: 60_000,
      maxSockets: 100, maxFreeSockets: 20,
      // No socket-level timeout — individual requests manage their own
    });
  }
  return agentPool[baseUrl];
}

// ============================================================
// PROVIDER LOADER
// ============================================================
function getTargets() {
  const targets = [];
  try {
    const data = JSON.parse(fs.readFileSync(KEYS_FILE, 'utf-8'));
    (data.providers || []).forEach((p, pi) => {
      if (p.enabled === false) return;
      const providerName = p.name || `P${pi + 1}`;
      const baseUrl = (p.baseUrl || '').replace(/\/$/, '');
      const keys = Array.isArray(p.apiKeys) ? p.apiKeys : (p.apiKey ? [p.apiKey] : []);
      keys.forEach((k, ki) => {
        if (k && !k.includes('PASTE_YOUR')) {
          targets.push({ name: `${providerName}[K${ki + 1}]`, providerName, baseUrl, apiKey: k.trim() });
        }
      });
    });
  } catch (e) { log('ERROR', `provider_keys.json read error: ${e.message}`); }
  return targets;
}

// ============================================================
// MODEL ADAPTATION (AgentRouter only)
// ============================================================
// AgentRouter only reliably serves claude-opus-4-8 — do NOT include claude-opus-5
// (it maps claude-opus-5 to an unknown backend with only web_search + image tools)
const AGENTROUTER_OK = new Set(['claude-opus-4-8', 'gpt-5.6-sol', 'deepseek-v4-flash']);
function adaptBody(rawBody, target) {
  if (!rawBody || rawBody.length === 0) return rawBody;
  try {
    const j = JSON.parse(rawBody.toString('utf-8'));
    if (target.providerName.toLowerCase().includes('agentrouter') && !AGENTROUTER_OK.has(j.model || '')) {
      j.model = (j.model || '').includes('4-8') ? 'claude-opus-4-8' : 'claude-opus-5';
      return Buffer.from(JSON.stringify(j));
    }
  } catch(e) {}
  return rawBody;
}

// ============================================================
// FORWARD ONE REQUEST — returns Promise<IncomingMessage>
// No response timeout: we only timeout waiting for the first byte,
// then let the stream flow freely until the upstream closes it.
// ============================================================
function forwardRequest(target, clientReq, reqBody) {
  return new Promise((resolve, reject) => {
    const u = new URL(target.baseUrl);
    const body = adaptBody(reqBody, target);

    // Build clean upstream headers — strip ALL hop-by-hop + our own auth
    const HOP_BY_HOP = new Set([
      'host', 'connection', 'keep-alive', 'proxy-authenticate', 'proxy-authorization',
      'te', 'trailers', 'transfer-encoding', 'upgrade', 'content-encoding'
    ]);
    const headers = {};
    for (const [k, v] of Object.entries(clientReq.headers)) {
      if (!HOP_BY_HOP.has(k.toLowerCase())) headers[k] = v;
    }
    headers['host']          = u.host;
    headers['x-api-key']     = target.apiKey;
    headers['authorization'] = `Bearer ${target.apiKey}`;
    if (body && body.length > 0) headers['content-length'] = Buffer.byteLength(body);
    else delete headers['content-length'];

    const proxyReq = https.request({
      agent:    getAgent(target.baseUrl),
      hostname: u.hostname,
      port:     u.port || 443,
      path:     clientReq.url,
      method:   clientReq.method,
      headers,
      // timeout here only covers waiting for upstream to send response HEADERS
      timeout:  CONNECT_TIMEOUT_MS
    }, proxyRes => {
      // Got response headers — resolve immediately so caller can pipe
      proxyReq.removeAllListeners('timeout'); // cancel the connect timeout
      resolve(proxyRes);
    });

    proxyReq.on('error', reject);
    proxyReq.on('timeout', () => {
      proxyReq.destroy(new Error(`Connect timeout ${CONNECT_TIMEOUT_MS}ms — ${target.name}`));
    });

    if (body && body.length > 0) proxyReq.write(body);
    proxyReq.end();
  });
}

// ============================================================
// PIPE RESPONSE — passes upstream headers through UNTOUCHED
// Critical: we must NOT modify content-type or inject fake request-ids
// Claude Code validates that request-id is Anthropic-issued
// ============================================================
function pipeResponse(proxyRes, clientRes) {
  if (clientRes.headersSent || clientRes.destroyed || clientRes.writableEnded) return;

  // Pass upstream headers through completely unchanged
  // ONLY strip hop-by-hop headers that must not be forwarded downstream
  const HOP_BY_HOP_RESP = new Set(['transfer-encoding', 'connection', 'keep-alive', 'proxy-connection', 'upgrade']);
  const resHeaders = {};
  for (const [k, v] of Object.entries(proxyRes.headers)) {
    if (!HOP_BY_HOP_RESP.has(k.toLowerCase())) resHeaders[k] = v;
  }

  try {
    clientRes.writeHead(proxyRes.statusCode, resHeaders);
    proxyRes.pipe(clientRes, { end: true });

    // Extend client socket keepalive for long streaming responses
    if (clientRes.socket) {
      clientRes.socket.setKeepAlive(true, 30_000);
      clientRes.socket.setTimeout(0); // disable socket idle timeout for streams
    }
    if (proxyRes.socket) {
      proxyRes.socket.setKeepAlive(true, 30_000);
      proxyRes.socket.setTimeout(0);
    }
  } catch (e) {
    log('ERROR', `Pipe failed: ${e.message}`);
  }
}

// ============================================================
// ROUND-ROBIN STATE
// ============================================================
let rrIndex = 0;
function pickStart(targets) {
  const healthy = targets
    .filter(t => !isCircuitOpen(t))
    .sort((a, b) => ((HEALTH[circuitKey(a)] || {}).latencyMs || 500) - ((HEALTH[circuitKey(b)] || {}).latencyMs || 500));
  if (healthy.length === 0) return 0;
  const pick = healthy[rrIndex++ % healthy.length];
  return targets.indexOf(pick);
}

// ============================================================
// COMPACT RACE: fire all healthy keys simultaneously
// ============================================================
async function compactRace(targets, clientReq, reqBody, reqId) {
  const healthy = targets.filter(t => !isCircuitOpen(t));
  if (!healthy.length) return null;
  log('COMPACT', `[${reqId}] 🏁 Racing ${healthy.length} keys in parallel...`);

  return new Promise(resolve => {
    let resolved = false;
    let pending = healthy.length;

    healthy.forEach(t => {
      mHit(t.name, 'requests'); METRICS.totalRequests++;
      const start = Date.now();
      forwardRequest(t, clientReq, reqBody)
        .then(proxyRes => {
          const ms = Date.now() - start;
          if (!resolved && proxyRes.statusCode < 400) {
            resolved = true;
            recordSuccess(t); mHit(t.name, 'successes'); METRICS.totalSucceeded++;
            log('COMPACT', `[${reqId}] 🥇 ${t.name} won (HTTP ${proxyRes.statusCode}, ${ms}ms)`);
            resolve({ proxyRes, target: t });
          } else {
            proxyRes.resume();
            recordFailure(t); mHit(t.name, 'failures');
            if (!resolved && --pending === 0) resolve(null);
          }
        })
        .catch(err => {
          recordFailure(t); mHit(t.name, 'failures');
          log('COMPACT', `[${reqId}] ⚠️ ${t.name}: ${err.message}`);
          if (!resolved && --pending === 0) resolve(null);
        });
    });
  });
}

// ============================================================
// SEQUENTIAL FAILOVER (normal requests)
// ============================================================
async function sequentialFailover(targets, clientReq, reqBody, reqId, startIdx) {
  for (let attempt = 0; attempt < targets.length; attempt++) {
    if (clientReq.destroyed) return null;
    const t = targets[(startIdx + attempt) % targets.length];

    if (isCircuitOpen(t)) { METRICS.totalFailovers++; continue; }

    METRICS.totalRequests++; mHit(t.name, 'requests');
    const start = Date.now();

    try {
      const proxyRes = await forwardRequest(t, clientReq, reqBody);
      const ms = Date.now() - start;

      // Only rotate on hard auth/rate/server errors — not 404 (probe endpoints)
      const shouldFailover = CB_TRIP_CODES.has(proxyRes.statusCode);
      if (shouldFailover) {
        proxyRes.resume();
        recordFailure(t); mHit(t.name, 'failures'); METRICS.totalFailovers++;
        log('WARN', `[${reqId}] ⚠️ ${t.name} HTTP ${proxyRes.statusCode} (${ms}ms) → rotating`);
        continue;
      }
      if (proxyRes.statusCode >= 400) {
        // Non-circuit-breaking error (e.g. 404 on probe) — still return to client
        recordSuccess(t); mHit(t.name, 'successes'); METRICS.totalSucceeded++;
        log('INFO', `[${reqId}] ↩️  ${t.name} HTTP ${proxyRes.statusCode} (${ms}ms) passthrough`);
        return { proxyRes, target: t };
      }

      recordSuccess(t); mHit(t.name, 'successes'); METRICS.totalSucceeded++;
      log('INFO', `[${reqId}] ✅ ${t.name} HTTP ${proxyRes.statusCode} (${ms}ms)`);
      return { proxyRes, target: t };
    } catch(err) {
      recordFailure(t); mHit(t.name, 'failures'); METRICS.totalFailovers++;
      log('WARN', `[${reqId}] ⚠️ ${t.name} ${err.message} → rotating`);
    }
  }
  return null;
}

// ============================================================
// MAIN SERVER
// ============================================================
const server = http.createServer((clientReq, clientRes) => {
  // Status endpoint
  if (clientReq.method === 'GET' && clientReq.url === '/status') {
    const targets = getTargets();
    const upSec = Math.floor((Date.now() - METRICS.startTime) / 1000);
    clientRes.writeHead(200, { 'content-type': 'application/json' });
    return clientRes.end(JSON.stringify({
      version: '8.0', uptime: `${Math.floor(upSec/3600)}h ${Math.floor((upSec%3600)/60)}m`,
      activeKeys: targets.length,
      health: Object.fromEntries(targets.map(t => [t.name, HEALTH[circuitKey(t)] || {}])),
      circuits: Object.fromEntries(Object.entries(CIRCUIT).map(([k,v]) => [k, { open: !!v.openUntil, failures: v.failures }])),
      metrics: METRICS
    }, null, 2));
  }

  const reqId = 'R' + Date.now().toString(36) + Math.random().toString(36).slice(2,5);
  const reqStart = Date.now();
  const chunks = [];
  clientReq.on('data', c => chunks.push(c));
  clientReq.on('error', e => log('ERROR', `[${reqId}] Client error: ${e.message}`));

  clientReq.on('end', async () => {
    if (clientRes.destroyed) return;
    const reqBody = Buffer.concat(chunks);
    let model = '';
    try { model = JSON.parse(reqBody.toString('utf-8')).model || ''; } catch(e) {}

    const targets = getTargets();
    if (!targets.length) {
      clientRes.writeHead(502, { 'content-type': 'application/json' });
      return clientRes.end(JSON.stringify({ error: { message: 'No API keys configured.' } }));
    }

    const isCompact = reqBody.length > COMPACT_BODY_BYTES;
    log(isCompact ? 'COMPACT' : 'INFO',
      `[${reqId}] ${clientReq.method} ${clientReq.url} model=${model} size=${(reqBody.length/1024).toFixed(1)}KB keys=${targets.length} mode=${isCompact ? 'RACE' : 'RR'}`);

    const result = isCompact
      ? await compactRace(targets, clientReq, reqBody, reqId)
      : await sequentialFailover(targets, clientReq, reqBody, reqId, pickStart(targets));

    if (!result) {
      log('ERROR', `[${reqId}] ❌ All ${targets.length} keys failed. ${Date.now()-reqStart}ms total`);
      if (!clientRes.headersSent && !clientRes.destroyed) {
        clientRes.writeHead(502, { 'content-type': 'application/json' });
        clientRes.end(JSON.stringify({ error: { message: 'All API keys failed. Check balances.' } }));
      }
      return;
    }

    log('INFO', `[${reqId}] 🏁 Done via ${result.target.name} | total=${Date.now()-reqStart}ms`);
    pipeResponse(result.proxyRes, clientRes);
  });
});

// Never timeout the server-level socket — let streams live as long as needed
server.keepAliveTimeout = 0;
server.headersTimeout = 70_000;
server.requestTimeout = 0;

server.listen(PORT, '127.0.0.1', async () => {
  const targets = getTargets();
  const byProv = {};
  targets.forEach(t => { byProv[t.providerName] = (byProv[t.providerName] || 0) + 1; });
  log('INFO', '=======================================================');
  log('INFO', ' 🚀 Streaming-Safe Multi-Key Load-Balancer v8.0');
  log('INFO', ` Listening:  http://127.0.0.1:${PORT}`);
  log('INFO', ` Active Keys: ${targets.length} (${Object.entries(byProv).map(([p,n])=>`${p}×${n}`).join(', ')})`);
  log('INFO', ' Fixes: ✅ No fake request-id  ✅ No content-type override');
  log('INFO', '        ✅ No stream kill timeout  ✅ SSE pipes cleanly');
  log('INFO', `  Status: http://127.0.0.1:${PORT}/status`);
  log('INFO', '=======================================================');
  setTimeout(runHealthChecks, 2000);
});
