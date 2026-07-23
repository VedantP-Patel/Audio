import express from 'express';
import crypto from 'crypto';
import { createServer } from 'http';
import { createServer as createHttpsServer } from 'https';
import { Server as SocketIOServer } from 'socket.io';
import os from 'os';
import path from 'path';
import fs from 'fs';
import QRCode from 'qrcode';
import dgram from 'dgram';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

const app = express();
const http = createServer(app);

// ── Optional HTTPS server using cert.pem / key.pem from the project root ─────
// Enables AudioWorklet, SharedArrayBuffer, and WebRTC on phones that connect
// via LAN IP (non-localhost). Falls back silently if the cert files are absent.
const HTTPS_PORT = parseInt(process.env.HTTPS_PORT || '3443', 10);
let httpsServer = null;
let tlsCert = null;
try {
    const certPath = path.join(__dirname, 'cert.pem');
    const keyPath = path.join(__dirname, 'key.pem');
    if (fs.existsSync(certPath) && fs.existsSync(keyPath)) {
        tlsCert = { cert: fs.readFileSync(certPath), key: fs.readFileSync(keyPath) };
        httpsServer = createHttpsServer(tlsCert, app);
        console.log(`[TLS] cert.pem + key.pem loaded — HTTPS server will start on :${HTTPS_PORT}`);
    }
} catch (tlsErr) {
    console.warn('[TLS] Could not load cert/key — HTTPS disabled:', tlsErr.message);
}

// Attach Socket.IO to BOTH transports so phones on HTTPS get the same signaling hub
const io = new SocketIOServer(httpsServer || http, {
    maxHttpBufferSize: 1e7,
    pingTimeout: 60000,
    pingInterval: 15000,
    transports: ['websocket', 'polling']
});
if (httpsServer) {
    // Also attach to the plain HTTP server so localhost dev still works
    io.attach(http);
}

// Disable Nagle's algorithm (TCP_NODELAY) on all underlying net.Socket connections to eliminate ~40ms coalescing delay on small audio packets
const applyNoDelay = (socket) => { if (socket && typeof socket.setNoDelay === 'function') socket.setNoDelay(true); };
http.on('connection', applyNoDelay);
if (httpsServer) httpsServer.on('connection', applyNoDelay);
io.engine.on('connection', (rawSocket) => {
    if (rawSocket && rawSocket.request && rawSocket.request.socket && typeof rawSocket.request.socket.setNoDelay === 'function') {
        rawSocket.request.socket.setNoDelay(true);
    }
});



const startTime = Date.now();
let coarseNow = Date.now();
setInterval(() => { coarseNow = Date.now(); }, 50).unref();

const staticOpts = {
    etag: false,
    maxAge: 0,
    setHeaders: (res, filePath) => {
        // Unlock SharedArrayBuffer cross-origin requirements across all served assets
        res.setHeader('Cross-Origin-Opener-Policy', 'same-origin');
        res.setHeader('Cross-Origin-Embedder-Policy', 'credentialless');
        // Never cache HTML, SW, Wasm, or worklet JS — always serve fresh so phone gets latest fixes
        if (filePath.endsWith('.html') || filePath.endsWith('.wasm') || filePath.endsWith('.js') || filePath.endsWith('sw.js')) {
            res.setHeader('Cache-Control', 'no-cache, no-store, must-revalidate');
            res.setHeader('Pragma', 'no-cache');
            res.setHeader('Expires', '0');
        }
    }
};

// ── v4.0.0 Phase 2: Local Subnet UDP Multicast & mDNS Fan-Out Engine ──
// Opt-in only. Multicast fan-out sends UNENCRYPTED PCM to the whole subnet on every audio
// chunk, so anyone on the LAN can passively receive the stream. It is also pure overhead when
// no multicast receiver exists (the common case — browser receivers use WebRTC/Socket.IO, not
// this socket). Enable explicitly with ENABLE_UDP_MULTICAST=true when you actually have native
// multicast listeners and accept the plaintext-on-LAN tradeoff.

const MULTICAST_ADDR = '239.255.0.1';
const MULTICAST_PORT = 41234;
const UDP_MULTICAST_ENABLED = process.env.ENABLE_UDP_MULTICAST === 'true';
let udpMulticastSocket = null;

if (!UDP_MULTICAST_ENABLED) {
    console.log('[UDP Multicast] Disabled (set ENABLE_UDP_MULTICAST=true to enable local-subnet plaintext fan-out).');
} else try {
    udpMulticastSocket = dgram.createSocket({ type: 'udp4', reuseAddr: true });
    udpMulticastSocket.bind(MULTICAST_PORT, () => {
        try {
            udpMulticastSocket.setBroadcast(true);
            udpMulticastSocket.setMulticastTTL(2);
            udpMulticastSocket.setMulticastLoopback(true);
            // Option D: DSCP Expedited Forwarding (Voice Priority 0xB8) for router WMM priority
            try {
                if (dgram.SocketOption && dgram.SocketOption.IP_TOS) {
                    udpMulticastSocket.setOption(dgram.SocketOption.IP_TOS, 0xB8);
                } else if (typeof udpMulticastSocket.setOption === 'function') {
                    udpMulticastSocket.setOption(4, 1, 0xB8); // IPPROTO_IP=4, IP_TOS=1
                }
            } catch (tosErr) {
                // Ignore if OS limits IP_TOS modification
            }
            const ifaces = getNetworkInterfaces();
            for (const iface of ifaces) {
                try {
                    udpMulticastSocket.addMembership(MULTICAST_ADDR, iface.ip);
                } catch (e) {
                    // Ignore interface join errors
                }
            }
            console.log(`[UDP Multicast] Listening & broadcasting on ${MULTICAST_ADDR}:${MULTICAST_PORT} (DSCP 0xB8 Voice QoS)`);
        } catch (e) {
            console.warn('[UDP Multicast] Setup warning:', e.message);
        }
    });
    udpMulticastSocket.on('error', (err) => {
        console.warn('[UDP Multicast] Socket error:', err.message);
    });
} catch (err) {
    console.warn('[UDP Multicast] Init failed:', err.message);
}

app.use(express.static(path.join(__dirname, 'public'), staticOpts));
app.use(express.static(__dirname, staticOpts));

const PORT = process.env.PORT || 3000;

// ── IP Classification against local network interfaces ──────────────────────
function getNetworkInterfaces() {
    const interfaces = os.networkInterfaces();
    const results = [];
    for (const [name, addrs] of Object.entries(interfaces)) {
        for (const addr of addrs) {
            if (addr.family === 'IPv4' && !addr.internal) {
                const classified = classifyInterface(name, addr.address);
                // Only skip link-local (169.254.x.x) if it is a generic/unidentified disconnected adapter, NOT if it's Bluetooth PAN or USB Tethering
                if (addr.address.startsWith('169.254.') && classified.type === 'Network') continue;
                results.push({ name, ip: addr.address, ...classified });
            }
        }
    }
    return results;
}

function classifyInterface(name, ip) {
    const n = name.toLowerCase();
    const desc = (n + ' ' + ip);
    if (n.includes('bluetooth') || n.includes('pan') || n.includes('bnep') || ip.startsWith('192.168.44.') || n.includes('bt')) {
        return { type: 'Bluetooth PAN', icon: '🔵', label: 'BT PAN', color: '#8b5cf6' };
    }
    // USB Tethering: Android RNDIS appears as "Remote NDIS Compatible Device" or similar on Windows
    if (n.includes('usb') || n.includes('ndis') || n.includes('tether') || n.includes('rndis') ||
        n.includes('remote ndis') || n.includes('android') || n.includes('mobile') ||
        ip.startsWith('192.168.42.') || ip.startsWith('10.185.') || ip.startsWith('10.0.')) {
        return { type: 'USB Tethering (RNDIS)', icon: '🔌', label: 'USB', color: '#f59e0b' };
    }
    if (n.includes('hotspot') || n.includes('hosted') || ip.startsWith('192.168.137.')) {
        return { type: 'Wi-Fi Hotspot', icon: '📶', label: 'Hotspot', color: '#3b82f6' };
    }
    if (n.includes('wi-fi') || n.includes('wlan') || n.includes('wireless')) {
        return { type: 'Wi-Fi Network', icon: '📡', label: 'Wi-Fi', color: '#06b6d4' };
    }
    if (n.includes('ethernet') || n.includes('eth')) {
        return { type: 'Ethernet', icon: '⚡', label: 'LAN', color: '#10b981' };
    }
    return { type: 'Network', icon: '🌐', label: 'NET', color: '#64748b' };
}

function classifyReceiverIp(receiverIp) {
    if (!receiverIp || receiverIp === '127.0.0.1' || receiverIp === '::1') {
        return { type: 'Localhost', icon: '💻', label: 'Local', color: '#10b981' };
    }
    const ifaces = getNetworkInterfaces();
    const parts = receiverIp.split('.');
    for (const iface of ifaces) {
        const ifParts = iface.ip.split('.');
        if (parts[0] === ifParts[0] && parts[1] === ifParts[1] && parts[2] === ifParts[2]) {
            return { type: iface.type, icon: iface.icon, label: iface.label, color: iface.color };
        }
    }
    return { type: 'Network', icon: '🌐', label: 'NET', color: '#64748b' };
}

// ── REST endpoints ──────────────────────────────────────────────────────────
app.get('/api/network-info', async (req, res) => {
    const ifaces = getNetworkInterfaces();
    const results = await Promise.all(ifaces.map(async i => {
        const url = `http://${i.ip}:${PORT}/receiver.html`;
        let qrDataUrl = '';
        try {
            qrDataUrl = await QRCode.toDataURL(url, {
                margin: 1,
                width: 180,
                color: { dark: '#f8fafc', light: '#00000000' }
            });
        } catch (e) { }
        return {
            name: i.name,
            type: `${i.icon} ${i.type}`,
            label: i.label,
            color: i.color,
            ip: i.ip,
            url: url,
            qr: qrDataUrl
        };
    }));
    res.json({ port: PORT, interfaces: results });
});

app.get('/api/qr', async (req, res) => {
    try {
        const url = req.query.url || `http://localhost:${PORT}/receiver.html`;
        if (typeof url !== 'string' || url.length > 512 || (!url.startsWith('http://') && !url.startsWith('https://'))) {
            return res.status(400).send('Invalid or oversized URL parameter (must be http:// or https:// and <= 512 chars)');
        }
        const png = await QRCode.toBuffer(url, {
            margin: 1,
            width: 220,
            color: { dark: '#f8fafc', light: '#00000000' }
        });
        res.setHeader('Content-Type', 'image/png');
        res.setHeader('Cache-Control', 'public, max-age=3600');
        res.send(png);
    } catch (err) {
        res.status(500).send('QR Generation Error');
    }
});

app.get('/api/receivers', (req, res) => {
    const remoteIp = req.socket.remoteAddress;
    if (remoteIp !== '127.0.0.1' && remoteIp !== '::1' && remoteIp !== '::ffff:127.0.0.1') {
        return res.status(403).json({ error: 'Forbidden. Access restricted to localhost.' });
    }
    const list = [];
    for (const [id, info] of activeReceivers) {
        list.push({ id, sessionId: info.sessionId || null, ip: info.ip, connectedAt: info.connectedAt, connType: info.connType });
    }
    res.json({ count: list.length, receivers: list });
});

let productionTlsWarning = null;
if (process.env.NODE_ENV === 'production') {
    if (!process.env.TLS_ENABLED && !process.env.HTTPS_PORT) {
        productionTlsWarning = "Unencrypted ws:// detected in production. Enable TLS/WSS or place behind a reverse proxy to prevent eavesdropping and enable WebTransport.";
    }
}

// C6: Status endpoint
app.get('/api/status', (req, res) => {
    const uptimeSeconds = Math.floor((coarseNow - startTime) / 1000);
    res.json({
        status: 'ok',
        uptime: uptimeSeconds,
        broadcasters: activeBroadcasters.size,
        receivers: activeReceivers.size,
        port: PORT,
        version: '5.0.0',
        securityWarning: productionTlsWarning || undefined
    });
});

// Dynamic ICE & TURN Server Configuration
app.get('/api/ice-servers', (req, res) => {
    const iceServers = [
        { urls: 'stun:stun.l.google.com:19302' },
        { urls: 'stun:stun1.l.google.com:19302' }
    ];
    if (process.env.TURN_URL && process.env.TURN_USERNAME && process.env.TURN_CREDENTIAL) {
        iceServers.push({
            urls: process.env.TURN_URL,
            username: process.env.TURN_USERNAME,
            credential: process.env.TURN_CREDENTIAL
        });
    }
    if (process.env.COTURN_URL && process.env.COTURN_USERNAME && process.env.COTURN_CREDENTIAL) {
        iceServers.push({
            urls: process.env.COTURN_URL,
            username: process.env.COTURN_USERNAME,
            credential: process.env.COTURN_CREDENTIAL
        });
    }
    if (process.env.TWILIO_TURN_URL && process.env.TWILIO_TURN_USERNAME && process.env.TWILIO_TURN_CREDENTIAL) {
        iceServers.push({
            urls: process.env.TWILIO_TURN_URL,
            username: process.env.TWILIO_TURN_USERNAME,
            credential: process.env.TWILIO_TURN_CREDENTIAL
        });
    }
    if (process.env.METERED_TURN_URL && process.env.METERED_TURN_USERNAME && process.env.METERED_TURN_CREDENTIAL) {
        iceServers.push({
            urls: process.env.METERED_TURN_URL,
            username: process.env.METERED_TURN_USERNAME,
            credential: process.env.METERED_TURN_CREDENTIAL
        });
    }
    res.json({ iceServers });
});

// ── WebTransport / HTTP/3 QUIC Datagram Triplet Redundancy Negotiation ──────
const webTransportSessions = new Map(); // sessionId -> { pin, socketId, role, lastActive }

app.all('/transport/:pin/:sessionId', async (req, res) => {
    const { pin, sessionId } = req.params;
    if (!pin || !sessionId) {
        return res.status(400).json({ error: 'Missing pin or sessionId' });
    }
    webTransportSessions.set(sessionId, {
        pin,
        socketId: req.headers['x-socket-id'] || sessionId,
        role: req.query.role || 'receiver',
        lastActive: Date.now()
    });
    if (req.headers['sec-webtransport-http3-draft'] || req.method === 'CONNECT') {
        res.setHeader('Sec-WebTransport-Http3-Draft', req.headers['sec-webtransport-http3-draft'] || 'draft02');
        res.status(200).end();
    } else {
        res.status(200).json({
            status: 'negotiated',
            transport: 'QUIC Datagram / HTTP/3 WebTransport',
            pin,
            sessionId,
            timestamp: Date.now()
        });
    }
});

app.post('/api/transport-negotiate', express.json(), (req, res) => {
    const { pin, sessionId, socketId, role } = req.body || {};
    if (!pin || !sessionId) {
        return res.status(400).json({ error: 'Missing pin or sessionId' });
    }
    webTransportSessions.set(sessionId, {
        pin,
        socketId: socketId || sessionId,
        role: role || 'receiver',
        lastActive: Date.now()
    });
    res.status(200).json({
        status: 'ok',
        wtUrl: `/transport/${pin}/${sessionId}`,
        capabilities: ['QUIC', 'Datagrams', 'TripletRedundancy']
    });
});

// ── Socket State ────────────────────────────────────────────────────────────
const activeBroadcasters = new Set();
const activeReceivers = new Map();
const activeRooms = new Map(); // pin -> { broadcasterId, createdAt, timer }

function generateUniquePin() {
    let pin;
    let attempts = 0;
    do {
        pin = String(crypto.randomInt(100000, 1000000));
        attempts++;
    } while (activeRooms.has(pin) && attempts < 100);
    return pin;
}
const ipJoinTracker = new Map();
function checkIpRateLimit(ip, maxPerMin = 20) {
    const now = coarseNow;
    const rec = ipJoinTracker.get(ip) || { count: 0, reset: now };
    if (now - rec.reset > 60000) {
        rec.count = 0;
        rec.reset = now;
    }
    rec.count++;
    ipJoinTracker.set(ip, rec);
    return rec.count <= maxPerMin;
}
// Periodically evict stale rate-limit records so ipJoinTracker doesn't grow unbounded
// as unique IPs connect over time (each record is only meaningful for its 60s window).
setInterval(() => {
    const now = coarseNow;
    for (const [ip, rec] of ipJoinTracker) {
        if (now - rec.reset > 120000) ipJoinTracker.delete(ip);
    }
}, 120000).unref();

io.on('connection', (socket) => {
    console.log(`[Socket] Connected: ${socket.id}`);
    const clientVer = socket.handshake.auth && socket.handshake.auth.version;
    if (clientVer && typeof clientVer === 'string' && clientVer.split('.')[0] !== '5' && clientVer.split('.')[0] !== '4' && clientVer.split('.')[0] !== '2') {
        socket.emit('role-error', { message: `Protocol version mismatch: Client uses v${clientVer}, Server requires v5.x.x (or v2/v4 compatible).` });
    }
    socket.rateLimits = { chunks: 0, ice: 0, joins: 0, clock: 0, lastReset: coarseNow };
    function checkRateLimit(type, maxPerSec) {
        if (coarseNow - socket.rateLimits.lastReset > 1000) {
            socket.rateLimits.chunks = 0;
            socket.rateLimits.ice = 0;
            socket.rateLimits.joins = 0;
            socket.rateLimits.clock = 0;
            socket.rateLimits.lastReset = coarseNow;
        }
        if (type === 'chunk') {
            socket.rateLimits.chunks++;
            return socket.rateLimits.chunks <= maxPerSec;
        } else if (type === 'ice') {
            socket.rateLimits.ice++;
            return socket.rateLimits.ice <= maxPerSec;
        } else if (type === 'join') {
            socket.rateLimits.joins++;
            return socket.rateLimits.joins <= maxPerSec;
        } else if (type === 'clock') {
            socket.rateLimits.clock++;
            return socket.rateLimits.clock <= maxPerSec;
        }
        return true;
    }

    socket.on('join-broadcaster', (data) => {
        if ((process.env.BROADCASTER_SECRET || process.env.REQUIRE_BROADCASTER_AUTH === 'true') && (!data || data.secret !== process.env.BROADCASTER_SECRET)) {
            console.warn(`[Security] Unauthorized join-broadcaster attempt from ${socket.id}`);
            socket.emit('join-error', { reason: 'Unauthorized: Invalid or missing broadcaster secret.' });
            return;
        }
        let pin = data && data.pin ? String(data.pin).trim() : null;
        if (pin && activeRooms.has(pin)) {
            const oldRoom = activeRooms.get(pin);
            if (oldRoom.broadcasterId && oldRoom.broadcasterId !== socket.id) {
                const oldSocket = io.sockets.sockets.get(oldRoom.broadcasterId);
                if (oldSocket) {
                    oldSocket.emit('kicked', { reason: `A new Broadcaster has taken over room PIN ${pin}.` });
                    oldSocket.disconnect(true);
                }
                activeBroadcasters.delete(oldRoom.broadcasterId);
            }
            if (oldRoom.timer) clearTimeout(oldRoom.timer);
            // Re-bind all active receivers in this room to the new broadcaster socket ID
            for (const [recId, recInfo] of activeReceivers) {
                if (recInfo.pin === pin || recInfo.broadcasterId === oldRoom.broadcasterId) {
                    recInfo.broadcasterId = socket.id;
                    const recSocket = io.sockets.sockets.get(recId);
                    if (recSocket) {
                        recSocket.leave(`room:${oldRoom.broadcasterId}`);
                        recSocket.join(`room:${socket.id}`);
                    }
                }
            }
        } else if (pin && /^\d{4,8}$/.test(pin)) {
            // First-time custom PIN — not registered yet, so honor it instead of discarding it.
        } else {
            pin = generateUniquePin();
        }
        activeBroadcasters.add(socket.id);
        socket.role = 'broadcaster';
        const ROOM_TTL = 600 * 1000; // 10 minutes
        const timer = setTimeout(() => {
            if (activeRooms.has(pin) && activeRooms.get(pin).broadcasterId === socket.id) {
                let hasPairedReceivers = false;
                for (const [, info] of activeReceivers) {
                    if (info.pin === pin || info.broadcasterId === socket.id) {
                        hasPairedReceivers = true;
                        break;
                    }
                }
                if (!hasPairedReceivers) {
                    activeRooms.delete(pin);
                    socket.pin = null;
                    socket.emit('room-expired', { pin, reason: 'Room PIN expired after 10 minutes of inactivity.' });
                    console.log(`[Room] Expired PIN ${pin} for Broadcaster ${socket.id}`);
                }
            }
        }, ROOM_TTL);

        activeRooms.set(pin, { broadcasterId: socket.id, createdAt: coarseNow, timer });
        socket.pin = pin;

        console.log(`[Broadcaster] Registered: ${socket.id} with PIN: ${pin}`);
        socket.emit('broadcaster-registered', { id: socket.id, pin });

        for (const [receiverId, info] of activeReceivers) {
            if (info.pin === pin || info.broadcasterId === socket.id || activeBroadcasters.size <= 1 || !info.pin) {
                info.broadcasterId = socket.id;
                info.pin = pin;
                const recSocket = io.sockets.sockets.get(receiverId);
                if (recSocket) {
                    recSocket.join(`room:${socket.id}`);
                    recSocket.emit('receiver-registered', { id: receiverId, sessionId: info.sessionId, connType: info.connType, broadcasterId: socket.id, pin });
                }
                socket.emit('viewer-joined', {
                    viewerId: receiverId,
                    sessionId: info.sessionId,
                    viewerIp: info.ip,
                    connType: info.connType
                });
            }
        }
        socket.emit('listener-count-update', { count: activeReceivers.size });
    });

    function broadcastListenerCount() {
        for (const broadcasterId of activeBroadcasters) {
            let count = 0;
            for (const [recId, info] of activeReceivers) {
                if (info.broadcasterId === broadcasterId) count++;
            }
            io.to(broadcasterId).emit('listener-count-update', { count });
            const profile = count >= 2 ? 'multi-room' : 'auto';
            io.to(`room:${broadcasterId}`).emit('profile-update', { profile });
        }
    }

    socket.on('join-receiver', (data = {}) => {
        const cleanIp = (socket.handshake.address || '').replace(/^::ffff:/, '');
        if (!checkRateLimit('join', 5) || !checkIpRateLimit(cleanIp, 20)) {
            socket.emit('join-error', { reason: 'Rate limit exceeded: Too many join attempts from your IP address. Please try again in 1 minute.' });
            return;
        }
        let pin = data ? String(data.pin || data.room || '').trim() : '';
        if ((!pin || !activeRooms.has(pin)) && activeRooms.size === 1) {
            pin = activeRooms.keys().next().value;
        }
        if (!pin || !activeRooms.has(pin)) {
            socket.emit('join-error', { reason: 'PIN Invalid or Expired. Please check the 6-digit code or scan the QR code again.' });
            return;
        }
        const roomInfo = activeRooms.get(pin);
        const broadcasterId = roomInfo.broadcasterId;

        const connType = classifyReceiverIp(cleanIp);
        const sessionId = data && data.sessionId ? String(data.sessionId).trim() : socket.id;

        if (activeReceivers.has(socket.id) && socket.role === 'receiver') {
            const existing = activeReceivers.get(socket.id);
            const targetBroadcaster = broadcasterId || existing.broadcasterId;
            existing.pin = pin || existing.pin;
            existing.broadcasterId = targetBroadcaster;
            existing.sessionId = sessionId || existing.sessionId;
            socket.pin = existing.pin;
            socket.broadcasterId = targetBroadcaster;
            socket.sessionId = existing.sessionId;
            socket.join(`room:${targetBroadcaster}`);
            socket.emit('receiver-registered', {
                id: socket.id,
                sessionId: existing.sessionId,
                connType,
                broadcasterId: targetBroadcaster,
                pin: existing.pin
            });
            io.to(targetBroadcaster).emit('viewer-joined', {
                viewerId: socket.id,
                sessionId: existing.sessionId,
                viewerIp: cleanIp,
                connType
            });
            return;
        }

        // Check if this is a reconnection with an existing sessionId from a dropped socket
        let existingSlot = null;
        for (const [recId, info] of activeReceivers) {
            if (info.sessionId === sessionId && recId !== socket.id) {
                existingSlot = info;
                break;
            }
        }

        if (existingSlot) {
            activeReceivers.delete(existingSlot.id);
            activeReceivers.set(socket.id, {
                id: socket.id,
                sessionId,
                connectedAt: existingSlot.connectedAt || coarseNow,
                ip: cleanIp,
                connType,
                pin,
                broadcasterId
            });
            socket.role = 'receiver';
            socket.pin = pin;
            socket.broadcasterId = broadcasterId;
            socket.sessionId = sessionId;
            socket.join(`room:${broadcasterId}`);
            console.log(`[Receiver] Reconnected: ${existingSlot.id} -> ${socket.id} (Session: ${sessionId} | IP: ${cleanIp})`);
            socket.emit('receiver-registered', { id: socket.id, sessionId, connType, broadcasterId, pin });

            io.to(broadcasterId).emit('viewer-reconnected', {
                oldViewerId: existingSlot.id,
                newViewerId: socket.id,
                sessionId,
                viewerIp: cleanIp,
                connType
            });
            broadcastListenerCount();
            return;
        }

        activeReceivers.set(socket.id, {
            id: socket.id,
            sessionId,
            connectedAt: coarseNow,
            ip: cleanIp,
            connType,
            pin,
            broadcasterId
        });
        socket.role = 'receiver';
        socket.pin = pin;
        socket.broadcasterId = broadcasterId;
        socket.sessionId = sessionId;
        socket.join(`room:${broadcasterId}`);
        console.log(`[Receiver] Registered: ${socket.id} (Session: ${sessionId} | IP: ${cleanIp} | PIN: ${pin} | Broadcaster: ${broadcasterId})`);
        socket.emit('receiver-registered', { id: socket.id, sessionId, connType, broadcasterId, pin });

        io.to(broadcasterId).emit('viewer-joined', {
            viewerId: socket.id,
            sessionId,
            viewerIp: cleanIp,
            connType
        });
        broadcastListenerCount();
    });

    socket.on('kick-viewer', ({ viewerId }) => {
        if (socket.role !== 'broadcaster') {
            socket.emit('role-error', { message: 'Only a registered broadcaster can kick viewers.' });
            return;
        }
        if (!viewerId || !io.sockets.sockets.has(viewerId)) {
            socket.emit('signal-error', { code: 'TARGET_NOT_FOUND', message: 'Viewer to kick does not exist or disconnected.' });
            return;
        }
        const targetSocket = io.sockets.sockets.get(viewerId);
        if (targetSocket) {
            targetSocket.emit('kicked', { reason: 'Broadcaster closed this connection from Studio UI.' });
            targetSocket.disconnect(true);
        }
    });

    socket.on('dsp-override', (data) => {
        if (socket.role !== 'broadcaster') {
            socket.emit('role-error', { message: 'Only a registered broadcaster can send DSP overrides.' });
            return;
        }
        if (!data || !data.receiverId || !io.sockets.sockets.has(data.receiverId)) {
            socket.emit('signal-error', { code: 'TARGET_NOT_FOUND', message: 'Target receiver for DSP override does not exist or disconnected.' });
            return;
        }
        io.to(data.receiverId).emit('dsp-override', data);
    });

    socket.on('network-stats', (data) => {
        if (socket.role !== 'receiver' || !data) return;
        const info = activeReceivers.get(socket.id);
        if (info && info.broadcasterId && io.sockets.sockets.has(info.broadcasterId)) {
            io.to(info.broadcasterId).emit('network-stats', {
                viewerId: socket.id,
                burstLossRate: data.burstLossRate || 0,
                bandwidthEstimate: data.bandwidthEstimate || 0,
                fecEnabled: !!data.fecEnabled,
                ...data
            });
        }
    });

    socket.on('broadcaster-offer', ({ target, offer }) => {
        if (socket.role !== 'broadcaster') {
            socket.emit('role-error', { message: 'Only a registered broadcaster can send a broadcaster-offer.' });
            return;
        }
        if (!target || !io.sockets.sockets.has(target)) {
            socket.emit('signal-error', { code: 'TARGET_NOT_FOUND', message: 'Target receiver does not exist or disconnected mid-handshake.' });
            return;
        }
        const cleanIp = (socket.handshake.address || '').replace(/^::ffff:/, '');
        io.to(target).emit('broadcaster-offer', { sender: socket.id, offer, senderIp: cleanIp });
    });

    socket.on('viewer-answer', ({ target, answer }) => {
        if (socket.role !== 'receiver') {
            socket.emit('role-error', { message: 'Only a registered receiver can send a viewer-answer.' });
            return;
        }
        if (!target || !io.sockets.sockets.has(target)) {
            socket.emit('signal-error', { code: 'TARGET_NOT_FOUND', message: 'Target broadcaster does not exist or disconnected mid-handshake.' });
            return;
        }
        const cleanIp = (socket.handshake.address || '').replace(/^::ffff:/, '');
        io.to(target).emit('viewer-answer', { sender: socket.id, answer, senderIp: cleanIp });
    });

    socket.on('request-ice-restart', ({ target }) => {
        if (socket.role !== 'receiver') {
            socket.emit('role-error', { message: 'Only a registered receiver can request ICE restart.' });
            return;
        }
        if (!target || !io.sockets.sockets.has(target)) {
            socket.emit('signal-error', { code: 'TARGET_NOT_FOUND', message: 'Target broadcaster for ICE restart not found.' });
            return;
        }
        io.to(target).emit('request-ice-restart', { sender: socket.id });
    });

    socket.on('ice-candidate', ({ target, candidate }) => {
        if (!checkRateLimit('ice', 50)) return;
        if (target) {
            if (!io.sockets.sockets.has(target)) {
                socket.emit('signal-error', { code: 'TARGET_NOT_FOUND', message: 'ICE target does not exist or disconnected.' });
                return;
            }
            const cleanIp = (socket.handshake.address || '').replace(/^::ffff:/, '');
            io.to(target).emit('ice-candidate', { sender: socket.id, candidate, senderIp: cleanIp });
        } else {
            if (socket.role === 'broadcaster') {
                for (const [receiverId, info] of activeReceivers) {
                    if (!info.broadcasterId || info.broadcasterId === socket.id) {
                        io.to(receiverId).emit('ice-candidate', { sender: socket.id, candidate });
                    }
                }
            } else if (socket.role === 'receiver') {
                if (socket.broadcasterId) {
                    io.to(socket.broadcasterId).emit('ice-candidate', { sender: socket.id, candidate });
                } else if (activeBroadcasters.size > 0) {
                    io.to([...activeBroadcasters.keys()]).emit('ice-candidate', { sender: socket.id, candidate });
                }
            } else {
                socket.emit('role-error', { message: 'Cannot emit broadcast ICE candidates before registering role.' });
            }
        }
    });

    socket.on('audio-stream-chunk', (buf) => {
        // High-rate profiles like INSTANT (24 samples @ 48/96kHz) produce 2000-4000 pps per receiver. Set ceiling to 30000 pps to prevent self-inflicted dropouts during TCP relay fallback while still blocking DoS flood loops.
        if (!checkRateLimit('chunk', 30000)) return;
        if (socket.role === 'broadcaster') {
            io.to(`room:${socket.id}`).volatile.emit('audio-stream-chunk', buf);
            // O(1) Local Subnet Fan-Out via UDP Multicast
            if (udpMulticastSocket && buf && (Buffer.isBuffer(buf) || buf instanceof ArrayBuffer || ArrayBuffer.isView(buf))) {
                try {
                    const udpBuf = Buffer.isBuffer(buf) ? buf : Buffer.from(buf);
                    udpMulticastSocket.send(udpBuf, 0, udpBuf.length, MULTICAST_PORT, MULTICAST_ADDR);
                } catch (e) {
                    // Non-blocking UDP send
                }
            }
        } else {
            socket.emit('role-error', { message: 'Only a registered broadcaster can emit audio chunks.' });
        }
    });

    socket.on('audio-stream-chunk-targeted', ({ target, chunk, path }) => {
        if (!checkRateLimit('chunk', 30000)) return;
        if (socket.role === 'broadcaster' && target && chunk) {
            if (path) {
                io.to(target).volatile.emit('audio-stream-chunk-targeted', { chunk, path });
            } else {
                io.to(target).volatile.emit('audio-stream-chunk-targeted', chunk);
            }
        } else if (socket.role !== 'broadcaster') {
            socket.emit('role-error', { message: 'Only a registered broadcaster can emit targeted audio chunks.' });
        }
    });

    socket.on('clock-ping', ({ t0 }) => {
        if (!checkRateLimit('clock', 100)) return;
        socket.emit('clock-pong', { t0, t1: Date.now(), t2: Date.now() });
    });

    socket.on('disconnect', () => {
        console.log(`[Socket] Disconnected: ${socket.id} (${socket.role || 'unknown'})`);
        if (socket.role === 'broadcaster') {
            activeBroadcasters.delete(socket.id);
            if (socket.pin && activeRooms.has(socket.pin)) {
                const room = activeRooms.get(socket.pin);
                if (room && room.timer) clearTimeout(room.timer);
                activeRooms.delete(socket.pin);
            }
            io.to(`room:${socket.id}`).emit('broadcaster-disconnected', { broadcasterId: socket.id });
        } else if (socket.role === 'receiver') {
            const info = activeReceivers.get(socket.id);
            const targetBroadcaster = (info && info.broadcasterId) ? info.broadcasterId : null;
            activeReceivers.delete(socket.id);
            if (targetBroadcaster) {
                io.to(targetBroadcaster).emit('viewer-disconnected', { viewerId: socket.id });
            } else {
                for (const broadcasterId of activeBroadcasters) {
                    io.to(broadcasterId).emit('viewer-disconnected', { viewerId: socket.id });
                }
            }
            broadcastListenerCount();
        }
    });
});

http.listen(PORT, '0.0.0.0', () => {
    console.log(`\n======================================================`);
    console.log(`🎙️  Hi-Fi Lossless Studio — Port ${PORT}`);
    console.log(`======================================================`);
    for (const iface of getNetworkInterfaces()) {
        console.log(` ${iface.icon} [${iface.type}] http://${iface.ip}:${PORT}`);
        if (httpsServer) {
            console.log(`            ↳ 🔒 https://${iface.ip}:${HTTPS_PORT}  ← use this URL on your phone for AudioWorklet`);
        }
    }
    console.log(`📊 Status: http://localhost:${PORT}/api/status`);
    if (!httpsServer) {
        console.warn(`⚠️  [TLS] No cert.pem/key.pem found — running HTTP only. AudioWorklet requires HTTPS on non-localhost devices.`);
        console.warn(`   Generate a self-signed cert with: node -e "require('child_process').execSync('openssl req -x509 -newkey rsa:2048 -keyout key.pem -out cert.pem -days 365 -nodes -subj /CN=hifi-local', {stdio:'inherit'})"`);
    }
    if (productionTlsWarning) {
        console.warn(`⚠️  [SECURITY WARNING]: ${productionTlsWarning}`);
    }
    console.log(`======================================================\n`);
});

if (httpsServer) {
    httpsServer.listen(HTTPS_PORT, '0.0.0.0', () => {
        console.log(`🔒 HTTPS server active on port ${HTTPS_PORT} — AudioWorklet enabled for LAN devices`);
    });
}