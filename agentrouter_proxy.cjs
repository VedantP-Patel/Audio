const http = require('http');
const https = require('https');

const TARGET_HOST = 'agentrouter.org';
const PORT = 5055;

const server = http.createServer((clientReq, clientRes) => {
  const isStreaming = clientReq.headers['accept']?.includes('text/event-stream');
  
  const headers = { ...clientReq.headers };
  headers.host = TARGET_HOST;

  const options = {
    hostname: TARGET_HOST,
    port: 443,
    path: clientReq.url,
    method: clientReq.method,
    headers: headers,
    timeout: 300000 // 5 minutes
  };

  const proxyReq = https.request(options, (proxyRes) => {
    const resHeaders = { ...proxyRes.headers };
    
    // Normalize Content-Type
    const ct = resHeaders['content-type'] || '';
    if (ct.startsWith('text') && !ct.includes('event-stream')) {
      resHeaders['content-type'] = 'application/json; charset=utf-8';
    }

    // Ensure request-id is present for Anthropic SDK
    if (!resHeaders['request-id']) {
      resHeaders['request-id'] = 'req_' + Date.now().toString(36) + Math.random().toString(36).slice(2, 8);
    }

    clientRes.writeHead(proxyRes.statusCode, resHeaders);
    proxyRes.pipe(clientRes);
  });

  proxyReq.on('error', (err) => {
    console.error('[proxy-error]', err.message);
    if (!clientRes.headersSent) {
      clientRes.writeHead(502, { 'Content-Type': 'application/json' });
      clientRes.end(JSON.stringify({ error: { message: 'Proxy error: ' + err.message } }));
    }
  });

  clientReq.pipe(proxyReq);
});

server.listen(PORT, '127.0.0.1', () => {
  console.log(`[AgentRouter Proxy] listening on http://127.0.0.1:${PORT}`);
});
