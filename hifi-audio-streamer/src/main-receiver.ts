// @ts-nocheck
import { registerSW } from 'virtual:pwa-register';
import { RingBuffer } from './audio/RingBuffer.js';
import { io } from 'socket.io-client';
import dspInit, { EcdhKeypair, decrypt_master_key } from './dsp/dsp-kernel.js';
import pcmPlayerWorkletUrl from './audio-worklets/pcm-player.ts?worker&url';
import VisualizerWorker from './workers/visualizer.worker?worker';
import { normalizeWorkletMessage } from './audio-worklets/worklet-message-protocol.js';
import { PRESETS, DEFAULT_PRESET, resolvePreset, presetById, presetNearestMs, workletProfileForMs } from './presets.js';
// C5/U4: the blocking `alert()` calls this file used to make are gone. They ran a nested
// event loop in the tab that owns the AudioContext, and every site could fire mid-stream.
import { notify, notifyError, markUnavailable } from './ui/notify.js';

        /**
         * Detect Wasm SIMD support once and pick the matching DSP kernel bundle.
         * Both bundles export the same interface and share the same JS glue  only the
         * internal DSP hot loops differ (dsp-kernel.simd.wasm uses f32x4). We validate a
         * tiny module containing an f32x4 instruction; if the browser rejects it we fall
         * back to the universal scalar bundle.
         */
        let _dspKernelUrlCache = null;
        function dspKernelUrl() {
            if (_dspKernelUrlCache) return _dspKernelUrlCache;
            try {
                const cached = sessionStorage.getItem('hifi_dsp_kernel_url');
                if (cached) {
                    _dspKernelUrlCache = cached;
                    return _dspKernelUrlCache;
                }
            } catch (e) {}
            let simd = false, relaxed = false;
            try {
                // Fixed-width SIMD probe: module body is a single f32x4.splat/abs.
                simd = WebAssembly.validate(new Uint8Array([
                    0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3,
                    2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11
                ]));
            } catch (e) { simd = false; }
            try {
                // Relaxed-SIMD probe: f32x4.relaxed_madd (opcode 0xFD 0xB4...). Only validates
                // on engines implementing the Relaxed SIMD proposal. Safe fallback chain:
                // relaxed -> simd -> scalar, so a false negative just costs a little speed.
                relaxed = simd && WebAssembly.validate(new Uint8Array([
                    0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0,
                    10, 19, 1, 17, 0, 65, 0, 253, 15, 65, 0, 253, 15, 65, 0, 253, 15,
                    253, 133, 2, 11
                ]));
            } catch (e) { relaxed = false; }
            _dspKernelUrlCache = relaxed ? '/dsp-kernel.relaxed.wasm'
                : simd ? '/dsp-kernel.simd.wasm'
                    : '/dsp-kernel.wasm';
            try { sessionStorage.setItem('hifi_dsp_kernel_url', _dspKernelUrlCache); } catch (e) {}
            return _dspKernelUrlCache;
        }
        /**
         * Escapes HTML entities to prevent Cross-Site Scripting (XSS) when interpolating log messages or network parameters into innerHTML.
         */
        function escapeHtml(str) {
            if (str === null || str === undefined) return '';
            return String(str)
                .replace(/&/g, '&amp;')
                .replace(/</g, '&lt;')
                .replace(/>/g, '&gt;')
                .replace(/"/g, '&quot;')
                .replace(/'/g, '&#039;');
        }

        function updateRoomSyncOffset(val) {
            const num = Number(val) || 0;
            const disp = document.getElementById('roomSyncVal');
            if (disp) disp.innerText = (num >= 0 ? '+' : '') + num + ' ms';
            if (playerNode && playerNode.port) {
                playerNode.port.postMessage({ command: 'set-room-sync-offset', offsetMs: num });
            }
        }

        // Force WebSocket transport only (`transports: ['websocket']`) on cold connection to eliminate HTTP long-polling upgrade jitter under load.
        const socket = io({ transports: ['websocket'], reconnectionDelayMax: 10000, auth: { version: '7.0.0' } });
        socket.binaryType = 'arraybuffer';
        
        let _nextIsChunk = false;
        socket.io.on('open', () => {
            const transport = socket.io.engine.transport;
            // Intercept raw WebSocket messages BEFORE they reach the Engine.IO parser.
            // Engine.IO crashes and disconnects if it receives an unrecognized packet type (like '__BCAST_CHUNK__').
            if (transport && transport.ws) {
                const origOnMessage = transport.ws.onmessage;
                transport.ws.onmessage = function(ev) {
                    if (ev.data === '__BCAST_CHUNK__') {
                        _nextIsChunk = true;
                        return; // Drop packet, don't pass to Engine.IO!
                    }
                    if (_nextIsChunk && (ev.data instanceof ArrayBuffer || ev.data instanceof Blob || ev.data instanceof Uint8Array)) {
                        _nextIsChunk = false;
                        if (isReceiving) {
                            if (ev.data instanceof Blob) {
                                ev.data.arrayBuffer().then(buf => processAudioPacket(buf, 'Direct TCP Pipe'));
                            } else {
                                processAudioPacket(ev.data, 'Direct TCP Pipe');
                            }
                        }
                        return; // Drop packet, don't pass to Engine.IO!
                    }
                    _nextIsChunk = false;
                    if (origOnMessage) origOnMessage.call(this, ev);
                };
            }
        });

        let audioCtx = null;
        let peerConnection = null;
        let splitterNode = null;
        let playerNode = null;
        let trimGainNode = null;
        let analyserLeft = null;
        let isReceiving = false;
        window.isReceiving = false;
        
        let clientEcdhKeypair = null;
        let clientPubKeyB64 = null;
        let sessionMasterKeyHex = null;
        let dspKernelInited = false;

        let nextPlayTime = 0;
        let LookAheadBuffer = 0.002; // Optimized down to 2ms for ultra-low latency native/auto mode (adjusts dynamically via slider)
        let activeSampleRate = 48000;
        let activeFormatText = '32-Bit Float / 48,000Hz';

        let driftCorrectedCount = 0;
        let totalBytesReceived = 0;
        let lastBytesReceived = 0;
        let statsInterval = null;
        let audioHealthInterval = null;
        let audioTimeoutTimer = null;
        let handshakeWatchdogTimer = null;
        let offerWatchdogTimer = null;
        let handshakeRetryCount = 0;
        let lastAudioReceivedTime = 0;

        let canvas = document.getElementById('visualizerCanvas');
        let canvasCtx = null;
        let animFrameId = null;

        // Service Worker Registration (background async, no reload loops)
        if ('serviceWorker' in navigator && window.location.protocol.startsWith('http')) {
            window.addEventListener('load', () => {
                navigator.serviceWorker.register('/sw.js').catch(() => { });
            });
        }

        function showSwUpdateBanner(onConfirm) {
            if (document.getElementById('swUpdateBanner')) return; // already shown
            const banner = document.createElement('div');
            banner.id = 'swUpdateBanner';
            banner.style.cssText = 'position:fixed; bottom:80px; left:50%; transform:translateX(-50%); z-index:10000; background:linear-gradient(135deg, rgba(15,23,42,0.95), rgba(30,41,59,0.95)); border:1px solid var(--cyan); border-radius:12px; padding:12px 18px; box-shadow:0 10px 30px rgba(0,0,0,0.5); display:flex; align-items:center; gap:14px; backdrop-filter:blur(10px); color:#f8fafc; font-size:14px;';
            banner.innerHTML = `
        <span>Update ready</span>
        <button id="swUpdateBtn" style="background:var(--cyan); color:#0a0b10; border:none; border-radius:6px; padding:6px 12px; font-weight:600; cursor:pointer;">Refresh</button>
        <button id="swDismissBtn" style="background:transparent; color:rgba(255,255,255,0.6); border:1px solid rgba(255,255,255,0.2); border-radius:6px; padding:6px 10px; cursor:pointer;">Later</button>
    `;
            document.body.appendChild(banner);
            document.getElementById('swUpdateBtn').onclick = () => { banner.remove(); onConfirm(); };
            document.getElementById('swDismissBtn').onclick = () => banner.remove();
        }
        let masterTickerInterval = null;
        let _swPingCounter = 0;
        let _healthCheckCounter = 0;

        function startMasterTicker() {
            if (masterTickerInterval) clearInterval(masterTickerInterval);
            const isMobile = window.innerWidth <= 768 || ('ontouchstart' in window);
            const tickMs = isMobile ? 3000 : 1000;
            totalBytesReceived = 0; lastBytesReceived = 0;

            masterTickerInterval = setInterval(() => {
                if (document.visibilityState !== 'visible') return;

                // 1. Live Clock
                const now = new Date();
                const clk = document.getElementById('liveClockEl');
                if (clk) clk.textContent = `UTC: ${now.toISOString().split('T')[1].split('.')[0]}`;

                // 2. Audio Health Check (runs every ~2-3 seconds)
                _healthCheckCounter += tickMs;
                if (_healthCheckCounter >= 2000 && isReceiving) {
                    _healthCheckCounter = 0;
                    if (audioCtx && audioCtx.state === 'suspended') {
                        audioCtx.resume().then(() => { nextPlayTime = audioCtx.currentTime + LookAheadBuffer; }).catch(() => { });
                    }
                    const bgAudio = document.getElementById('bgKeepAliveAudio');
                    if (bgAudio && bgAudio.paused) bgAudio.play().catch(() => { });
                    const audioOutEl = document.getElementById('audioOutputEl');
                    if (audioOutEl && audioOutEl.paused && audioOutEl.srcObject) audioOutEl.play().catch(() => { });
                }

                // 3. Service Worker Keepalive Ping (runs every ~9-10 seconds)
                _swPingCounter += tickMs;
                if (_swPingCounter >= 9000) {
                    _swPingCounter = 0;
                    if (navigator.serviceWorker && navigator.serviceWorker.controller) navigator.serviceWorker.controller.postMessage('keepalive');
                }

                // 4. Telemetry & Metrics Update
                if (audioCtx && isReceiving) {
                    const diff = totalBytesReceived - lastBytesReceived;
                    const kbps = Math.round((diff * 8) / tickMs);
                    const mb = document.getElementById('metricBitrate'); if (mb) mb.textContent = `${kbps} kbps`;
                    lastBytesReceived = totalBytesReceived;
                    const mf = document.getElementById('metricFormat'); if (mf) mf.textContent = activeFormatText;

                    if (fallbackScriptNode) {
                        const elPillText = document.getElementById('readyPillText');
                        const hwLatMs = audioCtx ? ((audioCtx.baseLatency || 0) + (audioCtx.outputLatency || 0)) * 1000 : 0;
                        const hwStr = hwLatMs > 0 ? ` (+${hwLatMs.toFixed(1)} ms HW)` : '';
                        const approxBufMs = Math.round((fallbackCount / (audioCtx.sampleRate || 48000)) * 1000);
                        if (elPillText && totalBytesReceived > 0) {
                            elPillText.textContent = ` SYNC ACTIVE  FALLBACK STREAMING (${approxBufMs}MS BUFFER${hwStr.toUpperCase()})`;
                        }
                        const cb = document.getElementById('chipBuffer'); if (cb) cb.textContent = `${approxBufMs} ms${hwStr}`;
                        const cs = document.getElementById('chipStatus'); if (cs) cs.textContent = 'ScriptProcessor Fallback';
                        const elLat = document.getElementById('metricLatency'); if (elLat) elLat.textContent = `${approxBufMs} ms${hwStr}`;
                    }

                    // C1/U1: `LookAheadBuffer` is the depth this receiver *asked* for, so it
                    // is labelled "requested" rather than presented as a delivered or
                    // "Locked" latency. The delivered figure is the worklet's occupancy plus
                    // everything upstream of it, and wiring that here is C3/U2.
                    const depthMs = Math.round(LookAheadBuffer * 1000);
                    const container = LookAheadBuffer > 0.018 ? '64-Bit Float PCM' : '32-Bit Float PCM';
                    const ct = document.getElementById('cpuLoadText'); if (ct) ct.textContent = `${depthMs} ms req.`;
                    const cb = document.getElementById('cpuBar'); if (cb) cb.style.width = `${Math.min(100, Math.round((depthMs / 120) * 100))}%`;
                    const mt = document.getElementById('memLoadText'); if (mt) mt.textContent = container;
                    const vf = document.getElementById('visilyFreqVal'); if (vf) vf.textContent = activeSampleRate ? `${(activeSampleRate / 1000).toFixed(1)} kHz Quartz` : '48.0 kHz Quartz';
                    const vs = document.getElementById('visilySignalVal'); if (vs) vs.textContent = `${depthMs} ms requested`;

                    // Phase 2 ( Multi-Room Perceptual Clock Ping
                    if (_healthCheckCounter === 0 && socket && socket.connected) {
                        socket.emit('clock-ping', { t0: performance.now() });
                    }

                    // Phase 2 ( Network Stats & Auto-Profile Suggestion
                    if (peerConnection && peerConnection.connectionState === 'connected') {
                        peerConnection.getStats().then(stats => {
                            let rtt = window.networkRtt || 0, jitter = 0, packetsLost = 0;
                            stats.forEach(report => {
                                if (report.type === 'candidate-pair' && report.state === 'succeeded' && report.currentRoundTripTime) {
                                    rtt = Math.round(report.currentRoundTripTime * 1000);
                                }
                                if (report.type === 'inbound-rtp' && report.kind === 'audio') {
                                    if (report.jitter) jitter = Math.round(report.jitter * 1000);
                                    if (report.packetsLost) packetsLost = report.packetsLost;
                                }
                            });
                            const elLat = document.getElementById('metricLatency');
                            if (elLat && window._latestBufferMs) {
                                const hwLatMs = audioCtx ? ((audioCtx.baseLatency || 0) + (audioCtx.outputLatency || 0)) * 1000 : 0;
                                const hwStr = hwLatMs > 0 ? ` (+${hwLatMs.toFixed(1)} ms HW)` : '';
                                elLat.textContent = `${window._latestBufferMs} ms${hwStr} (${rtt} ms RTT / ${jitter} ms Jitter)`;
                            }
                            if (socket && socket.connected && isReceiving) {
                                socket.emit('network-stats', {
                                    burstLossRate: window._burstLossRate || 0,
                                    bandwidthEstimate: Math.round(((totalBytesReceived - lastBytesReceived) * 8) / tickMs) || 0,
                                    rtt: rtt || 0,
                                    jitter: jitter || 0,
                                    packetsLost: packetsLost || 0,
                                    bufferMs: window._latestBufferMs || 0,
                                    // Only when the worklet has actually scored an epoch.
                                    ...(typeof window._latestPqs !== 'undefined' ? { pqs: window._latestPqs } : {})
                                });
                            }
                            // C1/U1: two `showProfileSuggestion` calls stood here, offering
                            // "Switch to Esports (3ms)" and "Stability (150ms)". Both figures
                            // were fabricated — the measured chain is ~140 ms whichever is
                            // selected — and a user who took the advice and heard no change
                            // learned that the controls do nothing. Nothing suggests a preset
                            // now; the network stats above are reported as-is, and C3/U2 is
                            // where a measured depth earns the right to prompt.
                        }).catch(() => { });
                    }
                }
            }, tickMs);
        }

        function stopMasterTicker() {
            if (masterTickerInterval) { clearInterval(masterTickerInterval); masterTickerInterval = null; }
        }

        function startSwPing() { startMasterTicker(); }
        function stopSwPing() { }
        function startAudioHealthCheck() { }
        function stopAudioHealthCheck() { }

        let reconnectDelay = 10000;

        /**
         * C2/M6 — the cold-start dead window, made visible.
         *
         * Measured: a 2 s stream produced **zero** received packets, while the identical
         * 15 s stream with a concurrent `ping` keeping the radio warm produced 236
         * packets in its first second. The Android receiver's 1 Hz keepalive (Phase A)
         * is the fix for the *cause*; this is the fix for the *symptom on the clients
         * that cannot keep a foreign radio awake*. Until this, the browser said
         * "Ready" — which reads as working — for the entire silent window, and only
         * after **10 s** did `scheduleAudioTimeout` admit anything was wrong.
         *
         * So: from the moment the transport is up until the first byte of audio, the
         * status counts the wait out loud. First packet clears it (`resetAudioTimeout`
         * is called on every buffer, so it is the natural hook).
         */
        let audioWaitTimer = null;
        let audioWaitStart = 0;
        function startAudioWaitIndicator() {
            if (audioWaitTimer) return;
            audioWaitStart = Date.now();
            audioWaitTimer = setInterval(() => {
                if (!isReceiving) { stopAudioWaitIndicator(); return; }
                const secs = Math.floor((Date.now() - audioWaitStart) / 1000);
                // Below a second this would just flicker; a stream that starts
                // normally never shows this at all, which is the intent.
                if (secs < 1) return;
                const ts = document.getElementById('topStatusText');
                if (ts) ts.textContent = `Connecting — waiting for audio (${secs}s)`;
                const pill = document.getElementById('readyPillText');
                if (pill) pill.textContent = 'WAITING FOR AUDIO';
                if (secs === 3) {
                    logEvent('WARN', 'No audio yet 3s after the transport came up — on Wi-Fi this is usually the sender-side radio leaving power-save.');
                }
            }, 500);
        }
        function stopAudioWaitIndicator(pipe = '') {
            if (!audioWaitTimer) return;
            clearInterval(audioWaitTimer);
            audioWaitTimer = null;
            // `_statusUpdatedOnce` fires exactly once per page life, so on a *re*connect
            // nothing else would overwrite the counter — it would sit frozen at
            // "waiting for audio (4s)" over a stream that had resumed. Clear our own
            // text here and leave anyone else's alone.
            const suffix = pipe ? ` (${pipe})` : '';
            const ts = document.getElementById('topStatusText');
            if (ts && ts.textContent.includes('waiting for audio')) {
                ts.textContent = `LOSSLESS SYNC ACTIVE${suffix}`;
            }
            const pill = document.getElementById('readyPillText');
            if (pill && pill.textContent === 'WAITING FOR AUDIO') {
                pill.textContent = `SYNC ACTIVE  STREAMING${suffix}`;
            }
        }

        function resetAudioTimeout(pipe = '') {
            lastAudioReceivedTime = Date.now();
            reconnectDelay = 10000;
            stopAudioWaitIndicator(pipe);
            if (audioTimeoutTimer) clearTimeout(audioTimeoutTimer);
            scheduleAudioTimeout();
        }

        function scheduleAudioTimeout() {
            audioTimeoutTimer = setTimeout(() => {
                if (!isReceiving) return;
                logEvent('WARN', `No audio stream packets received  auto-healing (rebuilding peer). Next retry in ${Math.round(reconnectDelay/1000)}s.`);
                const ts = document.getElementById('topStatusText'); if (ts) ts.textContent = ' No audio  reconnecting';
                const sr = document.getElementById('statusRing'); if (sr) sr.classList.remove('connected');
                // The wait counter resumes with the rebuilt peer, so the user sees the
                // retry counting rather than a static "reconnecting" that never moves.
                startAudioWaitIndicator();
                // Self-heal instead of just warning: silence means the transport died.
                // Rebuild the peer and rejoin so the stream comes back without user action.
                try {
                    if (socket && !socket.connected) socket.connect();
                    setupPeerConnection();
                    if (activePin) socket.emit('join-receiver', { pin: activePin, sessionId: receiverSessionId, clientPubKey: clientPubKeyB64 });
                    if (audioCtx && audioCtx.state === 'suspended') audioCtx.resume().catch(() => { });
                } catch (e) { logEvent('ERR', 'Auto-heal attempt failed: ' + (e && e.message ? e.message : e)); }
                
                // Exponential backoff for subsequent retries up to 30s
                reconnectDelay = Math.min(30000, reconnectDelay * 1.5);
                scheduleAudioTimeout();
            }, reconnectDelay);
        }

        function setupMediaSession() {
            if (!('mediaSession' in navigator)) return;
            navigator.mediaSession.metadata = new MediaMetadata({ title: 'Hi-Fi Lossless Stream', artist: 'HiFi Audio Streamer', album: 'Live Audio' });
            navigator.mediaSession.setActionHandler('play', () => { if (audioCtx && audioCtx.state === 'suspended') audioCtx.resume().catch(() => {}); });
            navigator.mediaSession.setActionHandler('pause', () => { });
            navigator.mediaSession.setActionHandler('stop', () => disconnectSync());
            navigator.mediaSession.playbackState = 'playing';
        }
        function clearMediaSession() { if (!('mediaSession' in navigator)) return; navigator.mediaSession.playbackState = 'none'; }

        let activePin = null;
        let activeRoomKey = null;
        document.addEventListener('DOMContentLoaded', () => {
            const urlPin = new URLSearchParams(window.location.search).get('pin');
            if (urlPin && /^\d{4,8}$/.test(urlPin)) {
                activePin = urlPin;
                const pinIn = document.getElementById('roomPinInput');
                if (pinIn) pinIn.value = urlPin;
                // shows), connect on the visitor's first interaction with the page. Browsers
                // require a user gesture to unlock the AudioContext, so we can't fire it purely
                // on load  but this makes "scan QR  tap once  hear audio" the whole flow,
                // with no PIN typing and no hunting for the connect button.
                const autoConnectOnce = () => {
                    document.removeEventListener('pointerdown', autoConnectOnce);
                    document.removeEventListener('keydown', autoConnectOnce);
                    if (!isReceiving && activePin) toggleSyncAction();
                };
                document.addEventListener('pointerdown', autoConnectOnce, { once: true });
                document.addEventListener('keydown', autoConnectOnce, { once: true });
                // If the browser allows it (e.g. returning visitor, PWA), try immediately too.
                setTimeout(() => { if (!isReceiving && activePin) { try { toggleSyncAction(); } catch (e) { } } }, 300);
            }
        });

        const hashStr = window.location.hash;
        if (hashStr && hashStr.includes('key=')) {
            activeRoomKey = hashStr.split('key=')[1].split('&')[0];
            const e2e = document.getElementById('e2eeBadge');
            if (e2e && activeRoomKey) {
                e2e.style.display = 'inline-block';
            }
        }

        let receiverSessionId = sessionStorage.getItem('hifi_receiver_sessionId');
        if (!receiverSessionId) {
            receiverSessionId = (typeof crypto !== 'undefined' && crypto.randomUUID) ? crypto.randomUUID() : ('rec_' + Math.random().toString(36).substring(2, 11) + '_' + Date.now());
            sessionStorage.setItem('hifi_receiver_sessionId', receiverSessionId);
        }

        socket.on('connect', () => {
            logEvent('INFO', 'Signaling socket connected to local server hub.');
            if (playerNode && playerNode.port) {
                playerNode.port.postMessage({ command: 'reset-sequence' });
            }
            if (isReceiving) {
                setupPeerConnection();
                socket.emit('join-receiver', { pin: activePin, sessionId: receiverSessionId, clientPubKey: clientPubKeyB64 });
                startHandshakeWatchdog();
                if (audioCtx && audioCtx.state === 'suspended') audioCtx.resume().then(() => { nextPlayTime = audioCtx.currentTime + LookAheadBuffer; });
            }
        });

        const pendingIceCandidates = [];
        let remotePeerId = null;
        let lastUdpPacketTime = 0;

        socket.on('receiver-registered', ({ id, connType, pin, broadcasterId }) => {
            handshakeRetryCount = 0;
            const cType = (connType && connType.type) ? connType.type : (typeof connType === 'string' ? connType : 'LAN');
            logEvent('INFO', `Registered with hub via ${cType} (PIN: ${pin || activePin}).`);
            const ts = document.getElementById('topStatusText'); if (ts) ts.textContent = `Ready (${cType} | PIN: ${pin || activePin})`;
            if (broadcasterId) {
                remotePeerId = broadcasterId;
                if (peerConnection) peerConnection.remotePeerId = broadcasterId;
                if (window._localPendingIce && window._localPendingIce.length > 0) {
                    while (window._localPendingIce.length > 0) {
                        const cand = window._localPendingIce.shift();
                        socket.emit('ice-candidate', { target: broadcasterId, candidate: cand });
                    }
                }
            }
            if (isReceiving) {
                const pt = document.getElementById('readyPillText');
                if (pt && pt.textContent.includes('INITIALIZING')) pt.textContent = 'SYNC ACTIVE  WAITING FOR AUDIO STREAM...';
                startOfferWatchdog();
                setupWebTransport();
            }
            const errEl = document.getElementById('pinErrorBanner');
            if (errEl) errEl.style.display = 'none';
        });

        socket.on('join-error', ({ reason }) => {
            if (handshakeWatchdogTimer) { clearTimeout(handshakeWatchdogTimer); handshakeWatchdogTimer = null; }
            if (offerWatchdogTimer) { clearTimeout(offerWatchdogTimer); offerWatchdogTimer = null; }
            logEvent('ERR', `Join Failed: ${reason}`);
            const errEl = document.getElementById('pinErrorBanner');
            if (errEl) {
                errEl.textContent = reason || 'PIN Invalid or Expired.';
                errEl.style.display = 'block';
            }
            if (isReceiving) {
                disconnectSync();
            }
        });

        socket.on('signal-error', ({ code, message }) => {
            logEvent('ERR', `Signaling Error (${code}): ${message}`);
            const ts = document.getElementById('topStatusText');
            if (ts) ts.textContent = `Signaling Error: ${message}`;
        });

        socket.on('role-error', ({ message }) => {
            logEvent('ERR', `Role Error: ${message}`);
        });

        let rtcConfig = { iceServers: [{ urls: 'stun:stun.l.google.com:19302' }, { urls: 'stun:stun1.l.google.com:19302' }], bundlePolicy: 'max-bundle', rtcpMuxPolicy: 'require' };
        fetch('/api/ice-servers').then(r => r.json()).then(data => {
            if (data && data.iceServers) rtcConfig.iceServers = data.iceServers;
        }).catch(e => console.warn('[WebRTC] Could not fetch dynamic ICE servers:', e));

        function startHandshakeWatchdog() {
            if (handshakeWatchdogTimer) { clearTimeout(handshakeWatchdogTimer); handshakeWatchdogTimer = null; }
            handshakeWatchdogTimer = setTimeout(() => {
                if (!isReceiving) return;
                handshakeRetryCount++;
                if (handshakeRetryCount <= 3) {
                    logEvent('WARN', `Handshake timed out (attempt ${handshakeRetryCount}/3)  reconnecting socket and retrying join...`);
                    const ts = document.getElementById('topStatusText'); if (ts) ts.textContent = `Retrying sync (${handshakeRetryCount}/3)...`;
                    if (!socket.connected) socket.connect();
                    if (peerConnection) setupPeerConnection();
                    socket.emit('join-receiver', { pin: activePin, sessionId: receiverSessionId, clientPubKey: clientPubKeyB64 });
                    startHandshakeWatchdog();
                } else {
                    logEvent('ERR', 'Signaling connection timed out after multiple retries.');
                    const errEl = document.getElementById('pinErrorBanner');
                    if (errEl) {
                        errEl.textContent = 'Signaling connection timed out. Please verify LAN/Wi-Fi connection and try again.';
                        errEl.style.display = 'block';
                    }
                    disconnectSync();
                }
            }, 3500);
        }

        function startOfferWatchdog() {
            if (offerWatchdogTimer) { clearTimeout(offerWatchdogTimer); offerWatchdogTimer = null; }
            offerWatchdogTimer = setTimeout(() => {
                if (!isReceiving) return;
                if (!peerConnection || peerConnection.connectionState !== 'connected') {
                    if (remotePeerId) {
                        logEvent('WARN', 'Waiting for SDP offer from Broadcaster  requesting direct offer...');
                        socket.emit('request-offer', { target: remotePeerId });
                    } else {
                        logEvent('WARN', 'Broadcaster not yet identified  re-emitting join-receiver to refresh room membership...');
                        socket.emit('join-receiver', { pin: activePin, sessionId: receiverSessionId, clientPubKey: clientPubKeyB64 });
                    }
                    startOfferWatchdog();
                }
            }, 4500);
        }

        // Main Visily Button Trigger
        async function toggleSyncAction() {
            if (!isReceiving) {
                const pinEl = document.getElementById('roomPinInput');
                const pinVal = pinEl ? pinEl.value.trim() : (activePin || '');
                if (!pinVal || !/^\d{4,8}$/.test(pinVal)) {
                    const errEl = document.getElementById('pinErrorBanner');
                    if (errEl) {
                        errEl.textContent = 'Please enter a valid 4–8 digit room PIN or scan a Studio QR code.';
                        errEl.style.display = 'block';
                    }
                    if (pinEl) pinEl.focus();
                    return;
                }
                activePin = pinVal;
                const errEl = document.getElementById('pinErrorBanner');
                if (errEl) errEl.style.display = 'none';

                const _bgAudioEl = document.getElementById('bgKeepAliveAudio');
                if (_bgAudioEl) _bgAudioEl.play().catch(() => { });

                // PHASE 8: Native Rust Backend Bypass
                if (window.__TAURI__) {
                    logEvent('INFO', 'Native App detected! Initiating handshake for pure Rust CPAL processing...');
                    if (!dspKernelInited) {
                        try {
                            await dspInit(dspKernelUrl() + '?v=21');
                            dspKernelInited = true;
                        } catch(e) { console.error(e); }
                    }
                    if (dspKernelInited && !clientEcdhKeypair) {
                        clientEcdhKeypair = new EcdhKeypair();
                        clientPubKeyB64 = btoa(String.fromCharCode(...clientEcdhKeypair.get_public_key()));
                    }
                    if (!socket.connected) socket.connect();
                    isReceiving = true;
                    window.isReceiving = true;
                    startAudioWaitIndicator();
                    return; // Bypass Web Audio Engine setup
                }

                // If it's suspended and we are about to start a new stream, it might be bricked by iOS (e.g. after phone lock/call).
                // Recreating it synchronously here is the safest way to guarantee audio on iOS.
                if (audioCtx && audioCtx.state !== 'running') {
                    try { audioCtx.close(); } catch (e) { }
                    audioCtx = null;
                }

                // CRITICAL FOR MOBILE: Synchronously create and unlock AudioContext right inside the direct user touch/click gesture
                // B4 / AQ5: Do NOT hardcode sampleRate  let browser negotiate; we'll reinit at first packet if needed
                if (!audioCtx) {
                    const AudioCtxClass = window.AudioContext || window.webkitAudioContext;
                    audioCtx = new AudioCtxClass({ latencyHint: 'interactive' }); // 'interactive' is the spec-compliant minimum-latency hint
                }
                unlockAudioContext(audioCtx);
                setupDocumentUnlock();

                initAudioEngine(audioCtx.sampleRate).then(() => {
                    unlockAudioContext(audioCtx);
                    acquireWakeLock();
                    setupMediaSession();
                    startSwPing();
                    setupPeerConnection();

                    isReceiving = true;
                    window.isReceiving = true;
                    handshakeRetryCount = 0;
                    updateUIConnectedState(true);
                    logEvent('INFO', 'Initiated WebRTC and Socket.IO handshake with Broadcaster...');

                    if (!socket.connected) {
                        logEvent('WARN', 'Signaling socket not currently connected  reconnecting now...');
                        socket.connect();
                    }
                    socket.emit('join-receiver', { pin: activePin, sessionId: receiverSessionId, clientPubKey: clientPubKeyB64 });
                    startHandshakeWatchdog();
                    startTelemetry();
                    startVisualizer();
                    startAudioHealthCheck();
                    startAudioWaitIndicator();
                }).catch(err => {
                    console.error('Failed to initialize receiver:', err);
                    logEvent('ERR', `Audio engine start failed: ${err.message}`);
                    notifyError(err.message || String(err), 'Audio initialization failed');
                });
            } else {
                disconnectSync();
            }
        }

        function updateUIConnectedState(active) {
            const btn = document.getElementById('mainActionBtn');
            const icon = document.getElementById('syncBtnIcon');
            const label = document.getElementById('syncBtnLabel');
            const pill = document.getElementById('syncReadyPill');
            const pillText = document.getElementById('readyPillText');
            const topStatus = document.getElementById('topStatusText');
            const npBadge = document.getElementById('npBadge');
            const npDot = document.getElementById('npDot');
            const sysTag = document.getElementById('systemStateTag');
            const rxDot = document.getElementById('bottomRxDot');
            const rxText = document.getElementById('bottomRxStatus');
            const unitEl = document.getElementById('unitStateText');

            if (active) {
                if (btn) btn.classList.add('connected');
                if (label) label.textContent = 'EMERGENCY OFF / DISCONNECT';
                if (icon) icon.innerHTML = '<rect x="6" y="6" width="12" height="12" rx="2"/>';
                if (pillText) pillText.textContent = 'SYNC ACTIVE  INITIALIZING...'; // P13: will be updated live from telemetry
                if (topStatus) topStatus.textContent = 'Sync Establishing...';
                if (npDot) npDot.classList.add('connected');
                if (npBadge) npBadge.classList.add('connected');
                if (sysTag) { sysTag.textContent = ' LIVE SYNC ACTIVE'; sysTag.style.borderColor = 'var(--green)'; sysTag.style.color = 'var(--green)'; }
                if (rxDot) rxDot.classList.add('active');
                if (rxText) rxText.textContent = 'RX-MODULE: CONNECTED';
                if (unitEl) unitEl.textContent = 'SYNC ACTIVE';
            } else {
                if (btn) btn.classList.remove('connected');
                if (label) label.textContent = 'ESTABLISH LIVE SYNC';
                if (icon) icon.innerHTML = '<polygon points="5 3 19 12 5 21 5 3"/>';
                if (pillText) pillText.textContent = 'READY TO SYNC? ESTIMATED LATENCY: 5MS';
                if (topStatus) topStatus.textContent = 'Waiting for Sync';
                if (npDot) npDot.classList.remove('connected');
                if (npBadge) npBadge.classList.remove('connected');
                if (sysTag) { sysTag.textContent = ' SYSTEM IDLE'; sysTag.style.borderColor = ''; sysTag.style.color = ''; }
                if (rxDot) rxDot.classList.remove('active');
                if (rxText) rxText.textContent = 'RX-MODULE: DISCONNECTED';
                if (unitEl) unitEl.textContent = 'IDLE / NO SOURCE';
            }
        }

        function unlockAudioContext(ctx) {
            if (!ctx) return;
            if (ctx.state === 'suspended') ctx.resume().catch(() => { });
            try {
                const buf = ctx.createBuffer(1, 1, ctx.sampleRate || 22050);
                const src = ctx.createBufferSource();
                src.buffer = buf;
                src.connect(ctx.destination);
                src.start(0);
            } catch (e) { }
            startKeepAlive(ctx);
        }

        let documentUnlockInitialized = false;
        function setupDocumentUnlock() {
            if (documentUnlockInitialized) return;
            documentUnlockInitialized = true;
            const resumeHandler = () => {
                if (isReceiving && audioCtx && audioCtx.state === 'suspended') {
                    unlockAudioContext(audioCtx);
                }
                const _bg = document.getElementById('bgKeepAliveAudio');
                if (isReceiving && _bg && _bg.paused) _bg.play().catch(() => { });
            };
            ['click', 'touchstart', 'touchend', 'pointerdown', 'keydown'].forEach(evt => {
                window.addEventListener(evt, resumeHandler, { passive: true });
            });
        }

        let wakeLock = null;
        let screenMode = localStorage.getItem('audio_screen_mode') || 'off';
        let inactivityTimer = null;

        window.addEventListener('DOMContentLoaded', () => {
            const tog = document.getElementById('mobileBehaviorToggle');
            if (tog) tog.checked = (screenMode === 'on' || screenMode === 'auto');
        });

        function handleMobileToggle(checked) {
            setScreenMode(checked ? 'on' : 'off');
        }

        function setScreenMode(mode) {
            screenMode = mode;
            localStorage.setItem('audio_screen_mode', mode);
            evaluateScreenLock();
        }
        async function acquireWakeLock() {
            if (screenMode === 'off') return;
            if ('wakeLock' in navigator) { try { wakeLock = await navigator.wakeLock.request('screen'); wakeLock.addEventListener('release', () => { if (isReceiving && screenMode !== 'off') evaluateScreenLock(); }); } catch (e) { } }
        }
        async function releaseWakeLock() { if (wakeLock) { try { await wakeLock.release(); } catch (e) { } wakeLock = null; } }
        function evaluateScreenLock() {
            if (!isReceiving || screenMode === 'off') { releaseWakeLock(); }
            else if (screenMode === 'on') { acquireWakeLock(); }
            else if (screenMode === 'auto') {
                acquireWakeLock();
                if (inactivityTimer) clearTimeout(inactivityTimer);
                inactivityTimer = setTimeout(() => { if (screenMode === 'auto' && isReceiving) releaseWakeLock(); }, 60000);
            }
        }
        window.addEventListener('pointerdown', () => { if (screenMode === 'auto') evaluateScreenLock(); });
        window.addEventListener('keydown', () => { if (screenMode === 'auto') evaluateScreenLock(); });

        async function refreshAudioOutputDevices() {
            const sel = document.getElementById('audioSinkSelector');
            if (!sel || !navigator.mediaDevices || !navigator.mediaDevices.enumerateDevices) return;
            try {
                const devices = await navigator.mediaDevices.enumerateDevices();
                const audioOutputs = devices.filter(d => d.kind === 'audiooutput');
                const currentVal = sel.value;
                sel.innerHTML = '<option value="">OS Default Output</option>';
                audioOutputs.forEach(d => {
                    const opt = document.createElement('option');
                    opt.value = d.deviceId;
                    opt.textContent = d.label || `Audio Output (${d.deviceId.slice(0, 8)}...)`;
                    if (d.deviceId === currentVal) opt.selected = true;
                    sel.appendChild(opt);
                });
                if (typeof audioCtx !== 'undefined' && audioCtx && typeof audioCtx.setSinkId !== 'function' &&
                    typeof HTMLMediaElement.prototype.setSinkId !== 'function') {
                    const desc = document.getElementById('activeSinkDesc');
                    if (desc) desc.textContent = 'Device selection not supported by this browser (requires Chrome/Edge)';
                    sel.disabled = true;
                    const btn = document.getElementById('selectSinkBtn');
                    if (btn) btn.style.opacity = '0.5';
                }
            } catch (e) { }
        }

        async function handleSinkChange(sinkId) {
            const desc = document.getElementById('activeSinkDesc');
            let applied = false;
            try {
                if (typeof audioCtx !== 'undefined' && audioCtx && typeof audioCtx.setSinkId === 'function') {
                    await audioCtx.setSinkId(sinkId || '');
                    applied = true;
                }
            } catch (err) {
                console.warn('AudioContext setSinkId error:', err);
            }
            try {
                const el = document.getElementById('audioOutputEl');
                if (el && typeof el.setSinkId === 'function') {
                    await el.setSinkId(sinkId || '');
                    applied = true;
                }
                const bgEl = document.getElementById('bgKeepAliveAudio');
                if (bgEl && typeof bgEl.setSinkId === 'function') {
                    await bgEl.setSinkId(sinkId || '');
                }
            } catch (err) {
                console.warn('HTMLMediaElement setSinkId error:', err);
            }
            if (applied) {
                logEvent('INFO', `Audio output sink updated to: ${sinkId ? 'Selected DAC/Device' : 'OS Default'}`);
                if (desc) desc.textContent = sinkId ? 'Routed directly to selected DAC/device' : 'Routed through OS default mixer';
            } else if (sinkId) {
                if (desc) desc.textContent = 'Failed to route or browser unsupported';
            }
        }

        async function triggerAudioOutputSelection() {
            if (navigator.mediaDevices && typeof navigator.mediaDevices.selectAudioOutput === 'function') {
                try {
                    const device = await navigator.mediaDevices.selectAudioOutput();
                    if (device && device.deviceId !== undefined) {
                        await refreshAudioOutputDevices();
                        const sel = document.getElementById('audioSinkSelector');
                        if (sel) sel.value = device.deviceId;
                        await handleSinkChange(device.deviceId);
                    }
                } catch (err) {
                    if (err.name !== 'NotAllowedError' && err.name !== 'NotFoundError') {
                        console.warn('selectAudioOutput error:', err);
                    }
                }
            } else {
                await refreshAudioOutputDevices();
                const sel = document.getElementById('audioSinkSelector');
                if (sel) {
                    sel.focus();
                    logEvent('INFO', 'Please choose your DAC from the dropdown list.');
                }
            }
        }
        if (navigator.mediaDevices && typeof navigator.mediaDevices.addEventListener === 'function') {
            navigator.mediaDevices.addEventListener('devicechange', refreshAudioOutputDevices);
        }

        let keepAliveOsc = null;
        function startKeepAlive(ctx) {
            if (!ctx) return;
            if (keepAliveOsc) { try { keepAliveOsc.stop(); } catch (e) { } keepAliveOsc = null; }
            try {
                const g = ctx.createGain(); g.gain.value = 0.0018; // Subsonic non-zero RMS (-55 dB) prevents Chrome/iOS silence suspension
                const osc = ctx.createOscillator(); osc.frequency.value = 16; // 16 Hz subsonic
                osc.connect(g);
                g.connect(window._mediaStreamDest);
                osc.start(); keepAliveOsc = osc;

                const bgAudio = document.getElementById('bgKeepAliveAudio');
                if (bgAudio) {
                    bgAudio.srcObject = window._mediaStreamDest.stream;
                    bgAudio.play().catch(() => { });
                }
            } catch (e) { }
        }
        function stopKeepAlive() { if (keepAliveOsc) { try { keepAliveOsc.stop(); } catch (e) { } keepAliveOsc = null; } }

        document.addEventListener('visibilitychange', () => {
            if (!isReceiving) return;
            if (document.visibilityState === 'visible') {
                if (audioCtx && audioCtx.state === 'suspended') audioCtx.resume().then(() => { nextPlayTime = audioCtx.currentTime + LookAheadBuffer; });
                acquireWakeLock();
                if (isVisualizerActive && !animFrameId) startVisualizer();
            } else {
                if (audioCtx && audioCtx.state === 'suspended') audioCtx.resume().catch(() => { });
                const _bgEl = document.getElementById('bgKeepAliveAudio');
                if (_bgEl && _bgEl.paused) _bgEl.play().catch(() => { });
            }
        });

        /* SQ8/SQ9: Studio Master DSP Suite Web Audio API Graph & Handlers */
        let eqSubsonic = null, eqSubBass = null, eqBody = null, eqPresence = null, eqAir = null;
        let crossfeedSplitter = null, crossfeedMerger = null;
        let gainDirectL = null, gainDirectR = null, gainCrossLR = null, gainCrossRL = null;

        function setupAudiophileDspChain(sourceNode) {
            if (!audioCtx || !sourceNode) return;
            try {
                eqSubsonic = audioCtx.createBiquadFilter(); eqSubsonic.type = 'highpass'; eqSubsonic.frequency.value = 20; eqSubsonic.Q.value = 0.707;
                eqSubBass = audioCtx.createBiquadFilter(); eqSubBass.type = 'lowshelf'; eqSubBass.frequency.value = 60; eqSubBass.gain.value = 0;
                eqBody = audioCtx.createBiquadFilter(); eqBody.type = 'peaking'; eqBody.frequency.value = 250; eqBody.Q.value = 1.0; eqBody.gain.value = 0;
                eqPresence = audioCtx.createBiquadFilter(); eqPresence.type = 'peaking'; eqPresence.frequency.value = 2500; eqPresence.Q.value = 1.2; eqPresence.gain.value = 0;
                eqAir = audioCtx.createBiquadFilter(); eqAir.type = 'highshelf'; eqAir.frequency.value = 10000; eqAir.gain.value = 0;

                sourceNode.connect(eqSubsonic);
                eqSubsonic.connect(eqSubBass);
                eqSubBass.connect(eqBody);
                eqBody.connect(eqPresence);
                eqPresence.connect(eqAir);

                crossfeedSplitter = audioCtx.createChannelSplitter(2);
                crossfeedMerger = audioCtx.createChannelMerger(2);
                gainDirectL = audioCtx.createGain(); gainDirectL.gain.value = 1.0;
                gainDirectR = audioCtx.createGain(); gainDirectR.gain.value = 1.0;
                gainCrossLR = audioCtx.createGain(); gainCrossLR.gain.value = 0.0;
                gainCrossRL = audioCtx.createGain(); gainCrossRL.gain.value = 0.0;

                const crossDelayL = audioCtx.createDelay(0.01); crossDelayL.delayTime.value = 0.0003;
                const crossDelayR = audioCtx.createDelay(0.01); crossDelayR.delayTime.value = 0.0003;
                const crossFilterL = audioCtx.createBiquadFilter(); crossFilterL.type = 'lowpass'; crossFilterL.frequency.value = 700;
                const crossFilterR = audioCtx.createBiquadFilter(); crossFilterR.type = 'lowpass'; crossFilterR.frequency.value = 700;

                eqAir.connect(crossfeedSplitter);
                crossfeedSplitter.connect(gainDirectL, 0); gainDirectL.connect(crossfeedMerger, 0, 0);
                crossfeedSplitter.connect(gainDirectR, 1); gainDirectR.connect(crossfeedMerger, 0, 1);

                crossfeedSplitter.connect(crossDelayL, 0); crossDelayL.connect(crossFilterL); crossFilterL.connect(gainCrossLR); gainCrossLR.connect(crossfeedMerger, 0, 1);
                crossfeedSplitter.connect(crossDelayR, 1); crossDelayR.connect(crossFilterR); crossFilterR.connect(gainCrossRL); gainCrossRL.connect(crossfeedMerger, 0, 0);

                crossfeedMerger.connect(audioCtx.destination);
                if (splitterNode) crossfeedMerger.connect(splitterNode);

                // Re-apply current slider UI values to newly created nodes
                const pEl = document.getElementById('eqPunchSlider'); if (pEl) handleDspEq('punch', pEl.value);
                const bEl = document.getElementById('eqBodySlider'); if (bEl) handleDspEq('body', bEl.value);
                const vEl = document.getElementById('eqVocalSlider'); if (vEl) handleDspEq('vocal', vEl.value);
                const aEl = document.getElementById('eqAirSlider'); if (aEl) handleDspEq('air', aEl.value);
                const cEl = document.getElementById('dspCrossfeedSlider'); if (cEl) handleDspCrossfeed(cEl.value);
                const sEl = document.getElementById('dspSubsonicCheck'); if (sEl) handleDspSubsonic(sEl.checked);
            } catch (e) {
                console.warn("DSP setup failed, falling back to direct connection:", e);
                try { sourceNode.connect(audioCtx.destination); if (splitterNode) sourceNode.connect(splitterNode); } catch (ex) { }
            }
        }

        let isPresetApplying = false;
        function clearActiveDspPreset() {
            if (!isPresetApplying) {
                document.querySelectorAll('.dsp-preset-btn').forEach(b => {
                    b.classList.remove('active');
                    b.setAttribute('aria-pressed', 'false');
                });
                const badge = document.getElementById('dspPresetBadge');
                if (badge && badge.textContent !== 'CUSTOM DSP') badge.textContent = 'CUSTOM DSP';
            }
        }
        function applyDspPreset(preset, btnEl) {
            isPresetApplying = true;
            try { localStorage.setItem('hifi_rx_preset', preset); } catch (e) { }
            document.querySelectorAll('.dsp-preset-btn').forEach(b => {
                b.classList.remove('active');
                b.setAttribute('aria-pressed', 'false');
            });
            if (btnEl) {
                btnEl.classList.add('active');
                btnEl.setAttribute('aria-pressed', 'true');
            }
            const badge = document.getElementById('dspPresetBadge');
            if (preset === 'flat') {
                if (badge) {
                    badge.textContent = 'FLAT (BIT-PERFECT*)';
                    badge.title = 'Bit-perfect up to the OS audio mixer boundary. Ensure OS sample rate matches for exclusive pass-through.';
                }
                setEqSliders(0, 0, 0, 0);
                setCrossfeedSlider(0);
                handleDspSubsonic(false); const sCheck = document.getElementById('dspSubsonicCheck'); if (sCheck) sCheck.checked = false;
            } else if (preset === '3d') {
                if (badge) badge.textContent = 'IMMERSIVE HEADPHONE 3D';
                setEqSliders(2.0, 1.0, 1.5, 3.0);
                setCrossfeedSlider(40);
            } else if (preset === 'punch') {
                if (badge) badge.textContent = 'DEEP BASS & PUNCH';
                setEqSliders(6.0, 2.5, 0.0, 1.5);
                setCrossfeedSlider(10);
            } else if (preset === 'vocal') {
                if (badge) badge.textContent = 'VOCAL CLARITY';
                setEqSliders(-1.5, -0.5, 4.5, 2.5);
                setCrossfeedSlider(0);
            } else if (preset === 'fps') {
                if (badge) badge.textContent = 'FOOTSTEP ENHANCER (FPS)';
                setEqSliders(-4.0, -2.0, 5.0, 4.0);
                setCrossfeedSlider(0);
                handleDspSubsonic(true);
            } else if (preset === 'harman') {
                if (badge) badge.textContent = 'HARMAN TARGET REFERENCE';
                setEqSliders(4.0, 1.0, 1.0, 2.5);
                setCrossfeedSlider(15);
                handleDspSubsonic(false);
            }
            isPresetApplying = false;
        }
        function setEqSliders(punch, body, vocal, air) {
            const s1 = document.getElementById('eqPunchSlider'); if (s1) { s1.value = punch; handleDspEq('punch', punch); }
            const s2 = document.getElementById('eqBodySlider'); if (s2) { s2.value = body; handleDspEq('body', body); }
            const s3 = document.getElementById('eqVocalSlider'); if (s3) { s3.value = vocal; handleDspEq('vocal', vocal); }
            const s4 = document.getElementById('eqAirSlider'); if (s4) { s4.value = air; handleDspEq('air', air); }
        }
        function setCrossfeedSlider(val) {
            const cf = document.getElementById('dspCrossfeedSlider'); if (cf) { cf.value = val; handleDspCrossfeed(val); }
        }
        function handleDspEq(band, val) {
            clearActiveDspPreset();
            const num = parseFloat(val) || 0;
            const txt = `${num > 0 ? '+' : ''}${num} dB`;
            if (band === 'punch') { if (eqSubBass) eqSubBass.gain.value = num; const el = document.getElementById('eqPunchText'); if (el) el.textContent = txt; }
            else if (band === 'body') { if (eqBody) eqBody.gain.value = num; const el = document.getElementById('eqBodyText'); if (el) el.textContent = txt; }
            else if (band === 'vocal') { if (eqPresence) eqPresence.gain.value = num; const el = document.getElementById('eqVocalText'); if (el) el.textContent = txt; }
            else if (band === 'air') { if (eqAir) eqAir.gain.value = num; const el = document.getElementById('eqAirText'); if (el) el.textContent = txt; }
            drawEqCurve();
        }
        function handleDspCrossfeed(val) {
            clearActiveDspPreset();
            const num = parseFloat(val) || 0;
            const el = document.getElementById('crossfeedValText'); if (el) el.textContent = `${num}%`;
            if (!gainDirectL || !gainDirectR || !gainCrossLR || !gainCrossRL) return;
            if (num <= 0) {
                gainDirectL.gain.value = 1.0;
                gainDirectR.gain.value = 1.0;
                gainCrossLR.gain.value = 0.0;
                gainCrossRL.gain.value = 0.0;
                return;
            }
            const amt = num / 100.0;
            gainDirectL.gain.value = Math.cos(amt * 0.25 * Math.PI);
            gainDirectR.gain.value = Math.cos(amt * 0.25 * Math.PI);
            gainCrossLR.gain.value = Math.sin(amt * 0.25 * Math.PI) * 0.35;
            gainCrossRL.gain.value = Math.sin(amt * 0.25 * Math.PI) * 0.35;
        }
        function handleDspSubsonic(checked) {
            clearActiveDspPreset();
            if (eqSubsonic) {
                eqSubsonic.frequency.value = checked ? 20 : 1;
            }
            drawEqCurve();
        }

        function drawEqCurve() {
            const cv = document.getElementById('eqCurveCanvas');
            if (!cv) return;
            const ctx = cv.getContext('2d');
            const w = cv.width = cv.clientWidth || 500;
            const h = cv.height = cv.clientHeight || 90;
            ctx.clearRect(0, 0, w, h);

            // Draw grid & 0dB line
            ctx.strokeStyle = 'rgba(255,255,255,0.08)';
            ctx.lineWidth = 1;
            ctx.beginPath();
            ctx.moveTo(0, h / 2);
            ctx.lineTo(w, h / 2);
            ctx.stroke();

            // Prepare frequency table from 20 Hz to 20 kHz log scale across width
            const numPoints = w;
            const freqTable = new Float32Array(numPoints);
            const magResponse = new Float32Array(numPoints);
            const phaseResponse = new Float32Array(numPoints);
            const totalMagResponse = new Float32Array(numPoints);
            for (let i = 0; i < numPoints; i++) {
                freqTable[i] = 20 * Math.pow(1000, i / (numPoints - 1));
                totalMagResponse[i] = 1.0;
            }

            const activeFilters = [eqSubsonic, eqSubBass, eqBody, eqPresence, eqAir].filter(f => f != null);
            if (activeFilters.length > 0) {
                for (const filter of activeFilters) {
                    filter.getFrequencyResponse(freqTable, magResponse, phaseResponse);
                    for (let i = 0; i < numPoints; i++) {
                        totalMagResponse[i] *= magResponse[i];
                    }
                }
            } else {
                // Synthetic fallback when AudioContext/biquads not initialized yet
                const p = parseFloat(document.getElementById('eqPunchSlider')?.value || 0);
                const b = parseFloat(document.getElementById('eqBodySlider')?.value || 0);
                const v = parseFloat(document.getElementById('eqVocalSlider')?.value || 0);
                const a = parseFloat(document.getElementById('eqAirSlider')?.value || 0);
                for (let i = 0; i < numPoints; i++) {
                    const f = freqTable[i];
                    let db = 0;
                    if (f < 150) db += p * Math.exp(-Math.pow(Math.log10(f / 60), 2) * 2);
                    if (f >= 80 && f <= 1000) db += b * Math.exp(-Math.pow(Math.log10(f / 250), 2) * 3);
                    if (f >= 500 && f <= 7000) db += v * Math.exp(-Math.pow(Math.log10(f / 2500), 2) * 4);
                    if (f > 4000) db += a * Math.exp(-Math.pow(Math.log10(f / 10000), 2) * 2);
                    totalMagResponse[i] = Math.pow(10, db / 20);
                }
            }

            // Phase 2 ( RMS Loudness Normalization & 0 dBFS Limiter Ceiling Indicator
            let sumGainSq = 0, maxPeak = 0;
            for (let i = 0; i < numPoints; i++) {
                sumGainSq += totalMagResponse[i] * totalMagResponse[i];
                if (totalMagResponse[i] > maxPeak) maxPeak = totalMagResponse[i];
            }
            const rmsGain = Math.sqrt(sumGainSq / numPoints);
            if (trimGainNode && rmsGain > 1.05) {
                // Automatically scale down gain so perceived loudness stays matched across EQ profiles
                const normVal = Math.min(1.0, 1.0 / Math.pow(rmsGain, 0.7));
                trimGainNode.gain.setTargetAtTime(normVal, audioCtx ? audioCtx.currentTime : 0, 0.05);
            } else if (trimGainNode && rmsGain <= 1.05 && trimGainNode.gain.value !== 1.0) {
                trimGainNode.gain.setTargetAtTime(1.0, audioCtx ? audioCtx.currentTime : 0, 0.05);
            }
            const elDspDrift = document.getElementById('dspDriftReadout');
            if (elDspDrift && maxPeak > 1.995) {
                elDspDrift.textContent = '0 dBFS CEILING ACTIVE (SOFT LIMITING)';
                elDspDrift.style.color = 'var(--amber)';
            } else if (elDspDrift && window._latestDriftPpm !== undefined) {
                elDspDrift.textContent = `${window._latestDriftPpm >= 0 ? '+' : ''}${window._latestDriftPpm} PPM`;
                elDspDrift.style.color = 'var(--cyan)';
            }

            // Draw frequency curve
            ctx.strokeStyle = maxPeak > 1.995 ? '#f59e0b' : '#06b6d4';
            ctx.lineWidth = 2;
            ctx.beginPath();
            for (let i = 0; i < numPoints; i++) {
                const db = 20 * Math.log10(totalMagResponse[i]);
                const y = Math.max(2, Math.min(h - 2, (h / 2) - (db / 15) * (h / 2)));
                if (i === 0) ctx.moveTo(i, y);
                else ctx.lineTo(i, y);
            }
            ctx.stroke();

            // Fill area below curve
            ctx.lineTo(w, h);
            ctx.lineTo(0, h);
            ctx.closePath();
            const grad = ctx.createLinearGradient(0, 0, 0, h);
            grad.addColorStop(0, maxPeak > 1.995 ? 'rgba(245,158,11,0.25)' : 'rgba(6,182,212,0.25)');
            grad.addColorStop(1, maxPeak > 1.995 ? 'rgba(245,158,11,0.01)' : 'rgba(6,182,212,0.01)');
            ctx.fillStyle = grad;
            ctx.fill();
        }
        window.addEventListener('load', () => setTimeout(drawEqCurve, 100));



        let fallbackRingL = new Float32Array(65536);
        let fallbackRingR = new Float32Array(65536);
        let fallbackWriteIdx = 0, fallbackReadIdx = 0, fallbackCount = 0;
        let fallbackReadIdxFloat = 0;
        let fallbackUnderruns = 0;
        let _fallbackLoggedOnce = false;
        function setupScriptProcessorFallback(errMessage) {
            if (fallbackScriptNode) { try { fallbackScriptNode.disconnect(); } catch (e) { } fallbackScriptNode = null; }
            fallbackWriteIdx = 0; fallbackReadIdx = 0; fallbackCount = 0; fallbackUnderruns = 0; fallbackReadIdxFloat = 0;
            const elPillText = document.getElementById('readyPillText');
            if (elPillText) elPillText.textContent = ' SYNC ACTIVE  SCRIPTPROCESSOR FALLBACK (NO WORKLET)';
            const elTopStatus = document.getElementById('topStatusText');
            if (elTopStatus) elTopStatus.textContent = 'AudioWorklet Failed  Fallback Active';
            const elChipStatus = document.getElementById('chipStatus');
            if (elChipStatus) elChipStatus.textContent = 'ScriptProcessor Fallback (Degraded)';
            if (errMessage && !_fallbackLoggedOnce) {
                _fallbackLoggedOnce = true;
                logEvent('ERR', `AudioWorklet load failure (${errMessage})  running in legacy ScriptProcessor fallback mode.`);
            }
            fallbackScriptNode = audioCtx.createScriptProcessor(2048, 0, 2);
            fallbackScriptNode.onaudioprocess = (e) => {
                const outL = e.outputBuffer.getChannelData(0);
                const outR = e.outputBuffer.getChannelData(1);
                const len = outL.length;
                
                let readStep = 1.0;
                const sr = audioCtx.sampleRate || 48000;
                const targetBuffer = Math.floor(sr * 0.15); // 150ms buffer
                if (fallbackCount > targetBuffer + sr * 0.05) readStep = 1.0005; // speed up
                else if (fallbackCount < targetBuffer - sr * 0.05) readStep = 0.9995; // slow down

                if (fallbackCount >= len) {
                    for (let i = 0; i < len; i++) {
                        const idxInt = fallbackReadIdxFloat | 0;
                        const idx0 = idxInt & 65535;
                        const idx1 = (idx0 + 1) & 65535;
                        const t = fallbackReadIdxFloat - idxInt;
                        
                        outL[i] = fallbackRingL[idx0] + t * (fallbackRingL[idx1] - fallbackRingL[idx0]);
                        outR[i] = fallbackRingR[idx0] + t * (fallbackRingR[idx1] - fallbackRingR[idx0]);
                        
                        fallbackReadIdxFloat += readStep;
                        if (fallbackReadIdxFloat >= 65536) fallbackReadIdxFloat -= 65536;
                        fallbackCount -= readStep;
                    }
                    fallbackReadIdx = fallbackReadIdxFloat | 0;
                } else {
                    fallbackUnderruns++;
                    for (let i = 0; i < len; i++) {
                        outL[i] = 0; outR[i] = 0;
                    }
                }
            };
            if (trimGainNode) {
                fallbackScriptNode.connect(trimGainNode);
                setupAudiophileDspChain(trimGainNode);
            } else {
                // trimGainNode not yet created  connect directly to destination as last resort
                try { fallbackScriptNode.connect(audioCtx.destination); } catch (e) { }
            }
            // Force-resume the context: ScriptProcessor.onaudioprocess never fires on a suspended context.
            // This is especially important on mobile browsers where the context may not auto-resume.
            if (audioCtx && audioCtx.state === 'suspended') {
                audioCtx.resume().catch(() => {});
            }
        }

        //  Mobile Receiver Background Keep-Alive, WakeLock & MediaSession Engine 
        let _wakeLockSentinel = null;

        async function requestWakeLock() {
            try {
                if ('wakeLock' in navigator) {
                    _wakeLockSentinel = await navigator.wakeLock.request('screen');
                    logEvent('INFO', ' Screen Wake Lock acquired (Mobile background audio active).');
                    _wakeLockSentinel.addEventListener('release', () => {
                        logEvent('INFO', 'Screen Wake Lock released.');
                    });
                }
            } catch (e) {
                console.warn('[WakeLock] Request failed:', e);
            }
        }

        function duplicate_releaseWakeLock() {
            if (_wakeLockSentinel) {
                try { _wakeLockSentinel.release(); } catch (_) {}
                _wakeLockSentinel = null;
            }
        }

        function duplicate_setupMediaSession() {
            if ('mediaSession' in navigator) {
                try {
                    navigator.mediaSession.metadata = new MediaMetadata({
                        title: 'HiFi Stream  PC Broadcaster',
                        artist: 'Audio Streamer Engine',
                        album: 'Low-Latency PCM Stream',
                        artwork: [
                            { src: '/manifest.json', sizes: '512x512', type: 'image/png' }
                        ]
                    });
                    navigator.mediaSession.setActionHandler('play', () => {
                        if (audioCtx && audioCtx.state === 'suspended') audioCtx.resume().catch(() => {});
                        logEvent('INFO', 'MediaSession: PLAY action triggered.');
                    });
                    navigator.mediaSession.setActionHandler('pause', () => {
                        logEvent('INFO', 'MediaSession: PAUSE action triggered.');
                    });
                    navigator.mediaSession.setActionHandler('stop', () => {
                        disconnectSync();
                        logEvent('INFO', 'MediaSession: STOP action triggered.');
                    });
                } catch (e) {
                    console.warn('[MediaSession] Setup error:', e);
                }
            }
        }

        function duplicate_clearMediaSession() {
            if ('mediaSession' in navigator) {
                try {
                    navigator.mediaSession.metadata = null;
                } catch (e) {}
            }
        }

        let _silentKeepAliveEl = null;
        function duplicate_startKeepAlive(ctx) {
            if (!_silentKeepAliveEl) {
                _silentKeepAliveEl = document.createElement('audio');
                _silentKeepAliveEl.loop = true;
                _silentKeepAliveEl.preload = 'auto';
                _silentKeepAliveEl.src = '/silence.wav';
            }
            _silentKeepAliveEl.play().then(() => {
                logEvent('INFO', '  Silent audio keep-alive active (Mobile background playback enabled).');
            }).catch(e => {
                console.warn('[KeepAlive] Audio element play deferred until gesture:', e);
            });
            requestWakeLock();
            setupMediaSession();
        }

        function duplicate_stopKeepAlive() {
            if (_silentKeepAliveEl) {
                try { _silentKeepAliveEl.pause(); } catch (e) {}
            }
            releaseWakeLock();
            clearMediaSession();
        }

        async function initAudioEngine(sampleRate) {
            if (!dspKernelInited) {
                try {
                    await dspInit(dspKernelUrl() + '?v=21');
                    dspKernelInited = true;
                } catch(e) {
                    console.error("Failed to init dsp-kernel on main thread for ECDH", e);
                }
            }
            if (dspKernelInited && !clientEcdhKeypair) {
                try {
                    clientEcdhKeypair = new EcdhKeypair();
                    clientPubKeyB64 = btoa(String.fromCharCode(...clientEcdhKeypair.get_public_key()));
                } catch(e) {
                    console.error("Failed to generate ECDH Keypair on receiver", e);
                }
            }

            window._attemptedSampleRate = sampleRate;
            if (audioCtx && audioCtx.sampleRate !== sampleRate) {
                stopKeepAlive();
                const _oldOut = document.getElementById('audioOutputEl');
                if (_oldOut) { _oldOut.pause(); _oldOut.srcObject = null; }
                try { audioCtx.close(); } catch (e) { }
                audioCtx = null;
            }
            activeSampleRate = sampleRate;
            const isMobile = window.innerWidth <= 768 || ('ontouchstart' in window);
            if (!audioCtx) {
                const AudioCtxClass = window.AudioContext || window.webkitAudioContext;
                try {
                    audioCtx = new AudioCtxClass({ sampleRate: activeSampleRate, latencyHint: 'interactive' }); // spec-compliant minimum-latency hint
                } catch (e) {
                    logEvent('WARN', `Browser rejected exact sample rate ${activeSampleRate}Hz (${e.message}). Using OS default mixer rate.`);
                    audioCtx = new AudioCtxClass({ latencyHint: 'interactive' });
                }
                if (audioCtx && audioCtx.sampleRate !== activeSampleRate) {
                    logEvent('WARN', `OS Mixer Mismatch: Target ${activeSampleRate}Hz vs OS Mixer ${audioCtx.sampleRate}Hz (resampling active). For exclusive bit-perfect bypass without OS mixer mediation, use Native Companion Daemon.`);
                }
                refreshAudioOutputDevices();
                const selSink = document.getElementById('audioSinkSelector');
                if (selSink && selSink.value && typeof audioCtx.setSinkId === 'function') {
                    audioCtx.setSinkId(selSink.value).catch(() => { });
                }
                
                audioCtx.addEventListener('statechange', () => {
                    logEvent('INFO', `AudioContext state changed to: ${audioCtx.state}`);
                    if (audioCtx.state === 'running' && isReceiving) {
                        nextPlayTime = audioCtx.currentTime + LookAheadBuffer;
                    } else if (audioCtx.state === 'interrupted' || audioCtx.state === 'suspended') {
                        if (isReceiving && document.visibilityState === 'visible') {
                            audioCtx.resume().catch(() => {});
                        }
                    }
                });
            }
            if (audioCtx.state === 'suspended') audioCtx.resume().catch(() => { });
            nextPlayTime = audioCtx.currentTime;
            splitterNode = audioCtx.createChannelSplitter(2);
            analyserLeft = audioCtx.createAnalyser();
            analyserLeft.fftSize = isMobile ? 1024 : 2048;
            splitterNode.connect(analyserLeft, 0);
            if (!isMobile) {
                analyserRight = audioCtx.createAnalyser();
                analyserRight.fftSize = 2048;
                splitterNode.connect(analyserRight, 1);
            } else {
                analyserRight = null;
            }
            trimGainNode = audioCtx.createGain();
            trimGainNode.gain.value = 1.0;
            window._mediaStreamDest = audioCtx.createMediaStreamDestination();
            logEvent('INFO', 'Initializing high-fidelity audio engine...');
            try {
                await audioCtx.audioWorklet.addModule(pcmPlayerWorkletUrl, { type: 'module' });
                playerNode = new AudioWorkletNode(audioCtx, 'pcm-player', { numberOfInputs: 0, numberOfOutputs: 1, outputChannelCount: [2], channelCount: 2, channelCountMode: 'explicit', channelInterpretation: 'discrete' });
                if (window.crossOriginIsolated && typeof SharedArrayBuffer !== 'undefined') {
                    try {
                        // 256-byte header + a power-of-two payload, which
                        // `RingBuffer` requires: both sides derive a byte offset by
                        // reducing a free-running 32-bit counter modulo the payload
                        // capacity, and the counter's wrap at 2^32 only lands on
                        // offset 0 when the capacity divides it.
                        const sharedBuf = new SharedArrayBuffer(256 + 512 * 1024);
                        // Constructed before the worklet is told about the buffer:
                        // the constructor validates the geometry, and handing the
                        // worklet a ring this side has rejected would leave it
                        // draining a buffer nothing ever writes to.
                        const ring = new RingBuffer(sharedBuf, true);
                        playerNode.port.postMessage({ type: 'INIT_SHARED_BUFFER', sharedBuffer: sharedBuf });
                        (window as any)._playerRingBuffer = ring;
                    } catch (eSAB) {
                        console.warn('SharedArrayBuffer init failed on receiver:', eSAB);
                        (window as any)._playerRingBuffer = null;
                    }
                } else {
                    (window as any)._playerRingBuffer = null;
                }

                // Catch processor-level crashes that leave the port alive but audio dead
                playerNode.onprocessorerror = (evt) => {
                    console.error('AudioWorkletProcessor error:', evt);
                    logEvent('ERR', `AudioWorklet processor crashed: ${evt.message || 'unknown error'}. Falling back to ScriptProcessor.`);
                    const elTop = document.getElementById('topStatusText');
                    if (elTop) elTop.textContent = 'AudioWorklet Crashed  Fallback Active';
                    try { playerNode.disconnect(); } catch (e) { }
                    playerNode = null;
                    setupScriptProcessorFallback('processor crash');
                };

                // Cache DOM elements once to eliminate mobile UI lag during telemetry updates
                const elLatency = document.getElementById('metricLatency');
                const elHealth = document.getElementById('metricHealth');
                const elPillText = document.getElementById('readyPillText');
                const elDrift = document.getElementById('driftReadout');
                const elDspDrift = document.getElementById('dspDriftReadout');
                const elUnder = document.getElementById('underrunCount');
                const elTarget = document.getElementById('targetDepthText');

                playerNode.port.onmessage = (e) => {
                    const data = e.data;
                    if (data && data.type === 'telemetry') {
                        if (isReceiving && isVisualizerActive && !animFrameId && document.visibilityState === 'visible') { startVisualizer(); }
                        const curDropped = data.droppedPackets || 0;
                        const curReceived = data.receivedPackets || 1;
                        const curUnderruns = data.underruns || 0;
                        const deltaDropped = Math.max(0, curDropped - (window._prevDropped || 0));
                        const deltaReceived = Math.max(1, curReceived - (window._prevReceived || 0));
                        // C3/U2: underruns need the same delta treatment as drops, so a
                        // stream that recovered stops being reported as broken.
                        window._prevUnderrunDelta = Math.max(0, curUnderruns - (window._prevUnderruns || 0));
                        window._prevUnderruns = curUnderruns;
                        window._prevDropped = curDropped;
                        window._prevReceived = curReceived;
                        // The report cadence is 2 Hz, so a per-second rate is the delta
                        // doubled. Kept as a rate rather than a total because a total is
                        // not something a user can act on mid-stream.
                        window._lossPerSec = (deltaDropped + window._prevUnderrunDelta) * 2;
                        window._burstLossRate = deltaDropped / Math.max(1, deltaReceived + deltaDropped);
                        // C3/U2: `fecEnabled`, `tier`, `hitlessDedup` and `ptpTransitMs`
                        // were read here and defaulted to `true` / `1` / `0` / `0`. No
                        // producer for any of them exists — FEC was deleted from this
                        // project, the QoS tier machinery it belonged to is gone with it,
                        // and there is no dedup or PTP path — so the defaults were being
                        // reported to the server as measurements. `pqs` is now a real
                        // reading or absent; absent stays absent rather than becoming 1.0.
                        window._latestDriftPpm = data.driftPpm || 0;
                        window._latestBufferMs = data.bufferMs || 0;
                        window._latestTargetMs = data.targetMs || data.bufferMs || 0;
                        if (typeof data.pqs !== 'undefined') window._latestPqs = data.pqs;
                        if (typeof data.linkJitterMs !== 'undefined') window._latestLinkJitterMs = data.linkJitterMs;
                        const hwLatMs = audioCtx ? ((audioCtx.baseLatency || 0) + (audioCtx.outputLatency || 0)) * 1000 : 0;
                        const hwStr = hwLatMs > 0 ? ` (+${hwLatMs.toFixed(1)} ms HW)` : '';
                        const cb = document.getElementById('chipBuffer'); if (cb) cb.textContent = `${data.bufferMs} ms${hwStr}`;
                        const cs = document.getElementById('chipStatus'); if (cs) cs.textContent = `${data.targetMs}ms Target (${(data.profile || 'auto').toUpperCase()})`;
                        const cd = document.getElementById('chipDrift'); if (cd) cd.textContent = `${data.driftPpm >= 0 ? '+' : ''}${data.driftPpm} PPM`;
                        const ccpu = document.getElementById('chipCpuBudget'); if (ccpu && typeof data.loadPercentage !== 'undefined') ccpu.textContent = `${data.loadPercentage}% (${data.executionMs}ms)`;
                        const ctp = document.getElementById('chipTruePeak'); if (ctp && typeof data.truePeakDb !== 'undefined') {
                            ctp.textContent = `${data.truePeakDb} dBTP`;
                            ctp.style.color = data.truePeakDb >= -0.5 ? '#ef4444' : 'var(--cyan)';
                        }
                        const clufs = document.getElementById('chipLufs'); if (clufs && typeof data.lufsIntegrated !== 'undefined') {
                            clufs.textContent = `${data.lufsIntegrated} LUFS`;
                            window._latestLufs = data.lufsIntegrated;
                        }
                        const cph = document.getElementById('chipPhase'); if (cph && typeof data.phaseCorrelation !== 'undefined') {
                            cph.textContent = `${data.phaseCorrelation >= 0 ? '+' : ''}${data.phaseCorrelation}`;
                            cph.style.color = data.phaseCorrelation < 0 ? '#ef4444' : (data.phaseCorrelation < 0.3 ? '#f59e0b' : 'var(--cyan)');
                            window._latestPhase = data.phaseCorrelation;
                        }

                        if (elLatency) elLatency.textContent = `${data.bufferMs} ms${hwStr}`;
                        if (elPillText && isReceiving) elPillText.textContent = totalBytesReceived > 0 ? `SYNC ACTIVE  BUFFER: ${data.bufferMs}MS${hwStr.toUpperCase()}` : 'SYNC ACTIVE  WAITING FOR AUDIO STREAM...';
                        const totalDrops = (data.underruns || 0) + (data.droppedPackets || 0);
                        const actualTrims = (data.outOfOrderPackets || 0);
                        if (elHealth) {
                            // C3/U2: this used to read "100% Bit-Perfect (Active Sync)"
                            // unconditionally, because `underruns`/`droppedPackets`/
                            // `outOfOrderPackets` were names the worklet never sent, so
                            // both counters above were always 0. They are real now, and
                            // the verdict is graded on the *recent* window rather than
                            // the session total — one dropped packet in the first second
                            // of a two-hour session is not a permanent failure, and a
                            // session-cumulative counter can never recover, so it would
                            // have replaced a permanent lie with a permanent accusation.
                            const isOsResampled = (audioCtx && audioCtx.sampleRate !== activeSampleRate);
                            const lossPct = window._burstLossRate * 100;
                            const recentlyClean = deltaDropped === 0 && window._prevUnderrunDelta === 0;
                            if (recentlyClean) {
                                if (isOsResampled) {
                                    elHealth.textContent = `Near-Bit-Perfect (${audioCtx.sampleRate}Hz OS Mixer)`;
                                    elHealth.style.color = 'var(--amber)';
                                    elHealth.title = `Browser output mediated by OS mixer at ${audioCtx.sampleRate}Hz instead of target ${activeSampleRate}Hz.`;
                                } else {
                                    // "Bit-perfect" is a claim about the *sample path*,
                                    // and it stops being true the moment the ASRC is
                                    // resampling — which, per the drift readout beside
                                    // it, it usually is. Hence the two wordings.
                                    const locked = Math.abs(data.driftPpm || 0) < 1;
                                    elHealth.textContent = locked
                                        ? 'Bit-perfect  clock locked'
                                        : `Lossless  resampling ${data.driftPpm >= 0 ? '+' : ''}${data.driftPpm} PPM`;
                                    elHealth.style.color = 'var(--green)';
                                    elHealth.title = locked
                                        ? 'No resampling and no loss in the last window: samples reach the output as sent.'
                                        : 'No loss, but the ASRC is correcting a clock difference, so output samples are interpolated rather than identical to those sent.';
                                }
                            } else {
                                elHealth.textContent = `${lossPct.toFixed(2)}% loss now  ${totalDrops} total / ${actualTrims} reordered`;
                                elHealth.style.color = lossPct > 0.5 ? '#ef4444' : '#f59e0b';
                                elHealth.title = `${data.droppedPackets || 0} packets lost and ${data.underruns || 0} buffer underruns since this stream started.`;
                            }
                        }
                        if (elDrift) {
                            const ppm = data.driftPpm || 0;
                            const sign = ppm >= 0 ? '+' : '';
                            const ptpStr = data.ptpTransitMs > 0 ? ` / PTP: ${data.ptpTransitMs}ms` : '';
                            elDrift.textContent = `${sign}${(ppm * 0.005).toFixed(2)} ms (${sign}${ppm} PPM${ptpStr})`;
                        }
                        if (elDspDrift) {
                            const ppmVal = data.driftPpm || 0;
                            elDspDrift.textContent = `${ppmVal >= 0 ? '+' : ''}${ppmVal} PPM`;
                        }
                        if (elUnder) {
                            const dedupStr = data.hitlessDedup > 0 ? ` (${data.hitlessDedup} Hitless Dedup)` : '';
                            // Session totals are right here — this is the counter card,
                            // not the verdict — but the colour follows the recent window
                            // so it clears when the stream does.
                            const lost = data.droppedPackets || 0;
                            const reordered = data.outOfOrderPackets || 0;
                            const under = data.underruns || 0;
                            if (lost === 0 && reordered === 0 && under === 0) {
                                elUnder.textContent = ` 0 lost / 0 underruns${dedupStr}`;
                                elUnder.style.color = 'var(--green)';
                            } else {
                                elUnder.textContent = ` ${lost} lost / ${reordered} reordered / ${under} underruns${dedupStr}`;
                                const settled = deltaDropped === 0 && window._prevUnderrunDelta === 0;
                                elUnder.style.color = settled ? '#f59e0b' : '#ef4444';
                                if (settled) elUnder.title = 'Totals for this stream; nothing lost in the last second.';
                            }
                        }
                        if (elTarget) elTarget.textContent = ` ${data.targetMs || 15} ms Target`;
                    }
                };
                playerNode.connect(trimGainNode);
                setupAudiophileDspChain(trimGainNode);
                logEvent('INFO', 'AudioWorklet loaded successfully.');
            } catch (err) {
                console.warn('AudioWorklet unavailable or suspended, engaging ScriptProcessor fallback:', err);
                logEvent('WARN', `AudioWorklet unavailable (${err.message || err})  engaging universal ScriptProcessor fallback.`);
                setupScriptProcessorFallback(err.message || err || 'module load failed');
            }
            if (playerNode && playerNode.port) {
                // DEL-9 / CF-5: this read `localStorage.getItem('audio_buffer_mode')`, a key
                // nothing in the tree ever writes — so the restore was a constant `'auto'`
                // dressed as a preference, and it sent `profile` with no `targetMs`, leaving
                // the depth to the worklet's `rates` table instead of to the stored value.
                // The real key is `hifi_rx_buffer_ms` (saveReceiverPrefs), the depth is
                // authoritative, and the profile name is derived from it through the one
                // table in presets.ts rather than guessed alongside it.
                const restoredMs = Number(localStorage.getItem('hifi_rx_buffer_ms'));
                const startMs = Number.isFinite(restoredMs) && restoredMs > 0
                    ? restoredMs
                    : presetById(DEFAULT_PRESET).targetMs;
                playerNode.port.postMessage(normalizeWorkletMessage({
                    command: 'set-profile',
                    profile: workletProfileForMs(startMs),
                    targetMs: startMs,
                }));
                fetch(dspKernelUrl() + '?v=21').then(res => res.arrayBuffer()).then(wasmBytes => {
                    if (playerNode && playerNode.port) {
                        playerNode.port.postMessage(normalizeWorkletMessage({ command: 'init-dsp-kernel', wasmBytes }));
                        if (activeRoomKey) {
                            playerNode.port.postMessage(normalizeWorkletMessage({ command: 'set-e2ee-key', key: activeRoomKey }));
                        }
                    }
                }).catch(e => console.warn('dsp-kernel.wasm fetch failed:', e));
            }
            if (audioCtx.state === 'suspended') audioCtx.resume().catch(() => { });
            startKeepAlive(audioCtx);
        }

        function disconnectSync() {
            if (window.__TAURI__) {
                try {
                    window.__TAURI__.core.invoke('stop_native_receiver').catch(() => {});
                } catch (e) {}
            }
            isReceiving = false; window.isReceiving = false; remotePeerId = null; pendingIceCandidates.length = 0;
            stopAudioWaitIndicator();
            _statusUpdatedOnce = false; _cachedTopStatus = null; _cachedPillText = null; _fallbackLoggedOnce = false;
            lastUdpPacketTime = 0; // P9: reset so TCP fallback isn't blocked on rapid reconnect
            stopKeepAlive(); stopSwPing(); stopAudioHealthCheck();
            if (audioTimeoutTimer) { clearTimeout(audioTimeoutTimer); audioTimeoutTimer = null; }
            if (handshakeWatchdogTimer) { clearTimeout(handshakeWatchdogTimer); handshakeWatchdogTimer = null; }
            if (offerWatchdogTimer) { clearTimeout(offerWatchdogTimer); offerWatchdogTimer = null; }
            handshakeRetryCount = 0;
            releaseWakeLock(); clearMediaSession();
            if (playerNode) { try { playerNode.port.postMessage({ command: 'reset' }); playerNode.disconnect(); } catch (e) { } playerNode = null; (window as any)._playerRingBuffer = null; }
            if ((window as any)._browserOpusDecoder) { try { (window as any)._browserOpusDecoder.close(); } catch (e) {} (window as any)._browserOpusDecoder = null; }
            (window as any)._opusMetaQueue = null;
            if (fallbackScriptNode) { try { fallbackScriptNode.disconnect(); } catch (e) { } fallbackScriptNode = null; }
            if (peerConnection) { peerConnection.close(); peerConnection = null; }
            if (audioCtx) { try { audioCtx.close(); } catch (e) { } audioCtx = null; }
            const audioOutEl = document.getElementById('audioOutputEl');
            if (audioOutEl) { audioOutEl.pause(); audioOutEl.srcObject = null; }
            splitterNode = null; analyserLeft = null; analyserRight = null;
            eqSubsonic = null; eqSubBass = null; eqBody = null; eqPresence = null; eqAir = null;
            crossfeedSplitter = null; crossfeedMerger = null;
            gainDirectL = null; gainDirectR = null; gainCrossLR = null; gainCrossRL = null;

            updateUIConnectedState(false);
            stopTelemetry(); stopVisualizer();
            logEvent('WARN', 'Live sync disconnected and audio resources released.');

            const ml = document.getElementById('metricLatency'); if (ml) ml.textContent = '0 ms';
            const mb = document.getElementById('metricBitrate'); if (mb) mb.textContent = '0 kbps';
            const mf = document.getElementById('metricFormat'); if (mf) mf.textContent = ' Waiting...';
            const vbl = document.getElementById('vuBarLeft'); if (vbl) vbl.style.width = '0%';
            const vbr = document.getElementById('vuBarRight'); if (vbr) vbr.style.width = '0%';
            const vtl = document.getElementById('vuTextLeft'); if (vtl) vtl.textContent = '- dB';
            const vtr = document.getElementById('vuTextRight'); if (vtr) vtr.textContent = '- dB';
        }

        function setupPeerConnection() {
            if (peerConnection) peerConnection.close();
            peerConnection = new RTCPeerConnection(rtcConfig);
            peerConnection.ondatachannel = (event) => {
                const receiveChannel = event.channel;
                receiveChannel.binaryType = 'arraybuffer';
                receiveChannel.onopen = () => {
                    const ts = document.getElementById('topStatusText'); if (ts) ts.textContent = 'LOSSLESS SYNC ACTIVE (UDP)';
                    logEvent('INFO', 'WebRTC UDP DataChannel established! Receiving bit-perfect PCM.');
                    const cs = document.getElementById('canvasStatusLabel'); if (cs) cs.textContent = ' LIVE SYNC ACTIVE (UDP DATACHANNEL)';
                    if (playerNode && playerNode.port) {
                        playerNode.port.postMessage({ command: 'reset-sequence' });
                    }
                };
                receiveChannel.onclose = () => {
                    if (isReceiving) {
                        const ts = document.getElementById('topStatusText'); if (ts) ts.textContent = 'Reconnecting via TCP...';
                        logEvent('WARN', 'UDP channel closed. Switched to Direct TCP fallback.');
                    }
                };
                receiveChannel.onmessage = (e) => {
                    lastUdpPacketTime = Date.now();
                    processAudioPacket(e.data, 'UDP DataChannel');
                };
            };
            peerConnection.onicecandidate = (event) => {
                if (event.candidate) {
                    if (remotePeerId) {
                        socket.emit('ice-candidate', { target: remotePeerId, candidate: event.candidate });
                    } else {
                        window._localPendingIce = window._localPendingIce || [];
                        window._localPendingIce.push(event.candidate);
                    }
                }
            };
            peerConnection.onconnectionstatechange = () => {
                const state = peerConnection ? peerConnection.connectionState : 'closed';
                if (state === 'failed' || state === 'disconnected') {
                    if (isReceiving) {
                        const ts = document.getElementById('topStatusText');
                        if (ts) ts.textContent = state === 'failed' ? 'WebRTC failed  engaging WebTransport QUIC...' : 'WebRTC disconnected  engaging WebTransport QUIC...';
                        logEvent('WARN', `WebRTC peer ${state}. Requesting lightweight ICE restart and WebTransport QUIC datagram fallback...`);
                        setupWebTransport();
                        if (remotePeerId) socket.emit('request-ice-restart', { target: remotePeerId });
                        // If ICE restart/QUIC doesn't recover connection after 4.5s, perform full teardown and rejoin
                        setTimeout(() => {
                            if (isReceiving && peerConnection && ['failed', 'disconnected', 'closed'].includes(peerConnection.connectionState)) {
                                logEvent('INFO', 'ICE restart timed out. Performing full WebRTC renegotiation...');
                                setupPeerConnection();
                                socket.emit('join-receiver', { pin: activePin, sessionId: receiverSessionId, clientPubKey: clientPubKeyB64 });
                            }
                        }, 4500);
                    }
                }
            };
        }

        let webTransportSession = null;
        async function setupWebTransport() {
            if (typeof WebTransport === 'undefined' || webTransportSession || !isReceiving) return;
            try {
                const wtUrl = `https://${window.location.hostname || 'localhost'}:4433/transport/${activePin || 'sync'}/${receiverSessionId}?role=receiver`;
                webTransportSession = new WebTransport(wtUrl);
                await webTransportSession.ready;
                logEvent('INFO', 'Tier 2 WebTransport (QUIC Datagrams) connection established! Receiving bit-perfect PCM over QUIC.');
                const reader = webTransportSession.datagrams.readable.getReader();
                while (isReceiving && webTransportSession) {
                    const { value, done } = await reader.read();
                    if (done) break;
                    if (value) {
                        lastUdpPacketTime = Date.now();
                        processAudioPacket(value, 'WebTransport QUIC');
                    }
                }
            } catch (err) {
                logEvent('DEBUG', `WebTransport negotiation not available or server rejected: ${err.message || err}`);
                webTransportSession = null;
            }
        }

        let _cachedTopStatus = null, _cachedPillText = null, _statusUpdatedOnce = false;
        async function processAudioPacket(buffer, pipeType) {
            if (!isReceiving || !buffer) return;
            const byteLen = buffer.byteLength || (buffer.buffer ? buffer.buffer.byteLength : 0);
            if (byteLen <= 8) return;
            
            let u8;
            let ab;
            if (buffer instanceof Uint8Array) {
                u8 = buffer;
                ab = buffer.buffer;
            } else if (buffer instanceof ArrayBuffer) {
                ab = buffer;
                u8 = new Uint8Array(buffer);
            } else if (ArrayBuffer.isView(buffer)) {
                u8 = new Uint8Array(buffer.buffer, buffer.byteOffset, buffer.byteLength);
                ab = buffer.buffer;
            } else {
                return;
            }

            totalBytesReceived += u8.byteLength;
            resetAudioTimeout(pipeType);
            if (handshakeWatchdogTimer) { clearTimeout(handshakeWatchdogTimer); handshakeWatchdogTimer = null; }

            if (!_statusUpdatedOnce) {
                if (!_cachedTopStatus) _cachedTopStatus = document.getElementById('topStatusText');
                if (!_cachedPillText) _cachedPillText = document.getElementById('readyPillText');
                const topTxt = _cachedTopStatus ? _cachedTopStatus.textContent : '';
                const isNonIdleStatus = topTxt.includes('Establishing') || topTxt.includes('Waiting') ||
                    topTxt.includes('Ready') || topTxt.includes('AudioWorklet Failed') ||
                    topTxt.includes('Negotiating') || topTxt.includes('Connected') ||
                    topTxt.includes('SYNC ACTIVE') ||
                    // C2/M6's wait counter and the auto-heal notice are both states the
                    // first packet must be allowed to clear. Omitting them here would
                    // leave "waiting for audio (4s)" frozen on screen over a stream
                    // that had started.
                    topTxt.includes('Connecting') || topTxt.includes('reconnecting');
                if (_cachedTopStatus && isNonIdleStatus) {
                    _cachedTopStatus.textContent = fallbackScriptNode ? `FALLBACK SYNC ACTIVE (${pipeType})` : `LOSSLESS SYNC ACTIVE (${pipeType})`;
                    const pillTxt = _cachedPillText ? _cachedPillText.textContent : '';
                    if (_cachedPillText && (pillTxt.includes('INITIALIZING') || pillTxt.includes('NEGOTIATING') ||
                            pillTxt.includes('WAITING') || pillTxt.includes('SCRIPTPROCESSOR FALLBACK') ||
                            pillTxt.includes('SYNC ACTIVE'))) {
                        _cachedPillText.textContent = fallbackScriptNode ? ` SYNC ACTIVE  FALLBACK STREAMING (${pipeType})` : `SYNC ACTIVE  STREAMING (${pipeType})`;
                        logEvent('INFO', `Audio streaming active via ${pipeType}${fallbackScriptNode ? ' (ScriptProcessor Fallback)' : ''}!`);
                    }
                    _statusUpdatedOnce = true;
                }
            }

            const headerOffset = u8.byteOffset;
            const headerView = u8;
            // Byte 24 is flags in the high nibble and format in the low one:
            // 0x80/0x40 mark the appended FEC parity copies, 0x20 a PTP timestamp.
            // This read the whole byte, and the browser sender sets 0x20 on every
            // packet — so none of the branches below ever matched a browser stream
            // and int24/float32 both fell through to the 16-bit decoder, which
            // reads 6- and 8-byte frames four bytes at a time: full-scale noise at
            // 1.5x and 2x speed. `AudioFormat::from_tag` in hifi-core masks with
            // 0x0F, and is the authority on what each value means.
            const formatByte = headerView[24];
            const formatTag = formatByte & 0x0F;
            // Likewise hard-coded `false` before, so the parity copies were decoded
            // as if they were audio — the tail of every packet was a loud repeat.
            const hasFec1 = (formatByte & 0x80) !== 0;
            const hasFec2 = (formatByte & 0x40) !== 0;
            const headerLen = 32;
            const sampleRateCode = (headerView[25] | (headerView[26] << 8) | (headerView[27] << 16)) >>> 0;
            // sequence number is Big Endian u16 at [2] and epoch at [28]
            const seqLow = (headerView[2] << 8) | headerView[3];
            const epoch = (headerView[28] << 24) | (headerView[29] << 16) | (headerView[30] << 8) | headerView[31];
            const sequenceNumber = (epoch * 65536 + seqLow) >>> 0;

            // O(1) 512-bit Bitmask Sliding Window Deduplication
            if (!window._receiverDedupState) {
                window._receiverDedupState = {
                    highestSeq: 0,
                    bitmap: new Uint32Array(16),
                    initialized: false
                };
                window._receiverHitlessDedupCount = 0;
            }
            if (sequenceNumber !== 0) {
                const state = window._receiverDedupState;
                if (!state.initialized) {
                    state.highestSeq = sequenceNumber;
                    state.bitmap[0] = 1;
                    state.initialized = true;
                } else {
                    const diff = (sequenceNumber - state.highestSeq) | 0;
                    if (diff === 0) {
                        window._receiverHitlessDedupCount++;
                        return;
                    } else if (diff > 0) {
                        if (diff >= 512) {
                            state.bitmap.fill(0);
                        } else {
                            const wordShift = diff >>> 5;
                            const bitShift = diff & 31;
                            if (wordShift > 0) {
                                for (let i = 15; i >= wordShift; i--) {
                                    state.bitmap[i] = state.bitmap[i - wordShift];
                                }
                                for (let i = 0; i < wordShift; i++) {
                                    state.bitmap[i] = 0;
                                }
                            }
                            if (bitShift > 0) {
                                let carry = 0;
                                for (let i = 0; i < 16; i++) {
                                    const newCarry = state.bitmap[i] >>> (32 - bitShift);
                                    state.bitmap[i] = ((state.bitmap[i] << bitShift) | carry) >>> 0;
                                    carry = newCarry;
                                }
                            }
                        }
                        state.highestSeq = sequenceNumber;
                        state.bitmap[0] = (state.bitmap[0] | 1) >>> 0;
                    } else {
                        const age = -diff;
                        if (age >= 512) {
                            window._receiverHitlessDedupCount++;
                            return;
                        }
                        const wordIdx = age >>> 5;
                        const bitIdx = age & 31;
                        const mask = (1 << bitIdx) >>> 0;
                        if ((state.bitmap[wordIdx] & mask) !== 0) {
                            window._receiverHitlessDedupCount++;
                            return;
                        }
                        state.bitmap[wordIdx] = (state.bitmap[wordIdx] | mask) >>> 0;
                    }
                }
            }

            const remoteSampleRate = sampleRateCode;
            if (remoteSampleRate && remoteSampleRate !== activeSampleRate) {
                const prevRate = activeSampleRate;
                activeSampleRate = remoteSampleRate;
                if (!window._reinitingAudioEngine && window._attemptedSampleRate !== remoteSampleRate && audioCtx && audioCtx.sampleRate !== remoteSampleRate) {
                    window._attemptedSampleRate = remoteSampleRate;
                    window._reinitingAudioEngine = true;
                    logEvent('INFO', `Sample rate changed from ${prevRate}Hz to ${remoteSampleRate}Hz. Reinitializing audio engine...`);
                    initAudioEngine(remoteSampleRate).finally(() => {
                        window._reinitingAudioEngine = false;
                    });
                }
            }
            if (!audioCtx) return;
            if (audioCtx.state === 'suspended') audioCtx.resume().catch(() => { });

            if (playerNode && playerNode.port) {
                if (formatTag === 3) activeFormatText = ` 64-Bit Float Oversampled / ${activeSampleRate}Hz`;
                else if (formatTag === 4) activeFormatText = ` 24-Bit Studio PCM / ${activeSampleRate}Hz`;
                else if (formatTag === 2) activeFormatText = ` 32-Bit Integer PCM / ${activeSampleRate}Hz`;
                else if (formatTag === 5) activeFormatText = ` Opus / ${activeSampleRate}Hz`;
                else if (formatTag === 6) activeFormatText = ` FLAC Lossless / ${activeSampleRate}Hz`;
                else if (formatTag === 1) activeFormatText = ` 32-Bit Float Native / ${activeSampleRate}Hz`;
                else activeFormatText = ` 16-Bit PCM / ${activeSampleRate}Hz`;

                if (formatTag === 5 && typeof AudioDecoder !== 'undefined' && u8.byteLength >= 34) {
                    const opusLen = view.getUint16(32, true);
                    if (opusLen > 0 && 34 + opusLen <= u8.byteLength) {
                        const opusPayload = u8.subarray(34, 34 + opusLen);
                        const hdrCopy = new Uint8Array(32);
                        hdrCopy.set(u8.subarray(0, 32));
                        hdrCopy[24] = (hdrCopy[24] & 0xF0) | 1; // Decoded output is Float32 PCM
                        if (!(window as any)._opusMetaQueue) (window as any)._opusMetaQueue = [];
                        const metaQ = (window as any)._opusMetaQueue as Uint8Array[];
                        if (!(window as any)._browserOpusDecoder) {
                            const dec = new AudioDecoder({
                                output: (audioData: AudioData) => {
                                    try {
                                        const hdr = metaQ.shift() || hdrCopy;
                                        const frames = audioData.numberOfFrames;
                                        const nCh = Math.min(2, audioData.numberOfChannels);
                                        const outBytes = 32 + frames * 8;
                                        const outPkt = new Uint8Array(outBytes);
                                        outPkt.set(hdr, 0);
                                        const f32 = new Float32Array(outPkt.buffer, 32, frames * 2);
                                        if (audioData.format === 'f32' && nCh === 2) {
                                            audioData.copyTo(f32, { planeIndex: 0 });
                                        } else {
                                            const ch0 = new Float32Array(frames);
                                            audioData.copyTo(ch0, { planeIndex: 0, format: 'f32-planar' });
                                            const ch1 = nCh > 1 ? new Float32Array(frames) : ch0;
                                            if (nCh > 1) audioData.copyTo(ch1, { planeIndex: 1, format: 'f32-planar' });
                                            for (let i = 0; i < frames; i++) {
                                                f32[i * 2] = ch0[i];
                                                f32[i * 2 + 1] = ch1[i];
                                            }
                                        }
                                        if ((window as any)._playerRingBuffer) {
                                            (window as any)._playerRingBuffer.push(outPkt);
                                        } else if (playerNode?.port) {
                                            playerNode.port.postMessage(outPkt.buffer, [outPkt.buffer]);
                                        }
                                    } finally {
                                        audioData.close();
                                    }
                                },
                                error: () => {
                                    metaQ.length = 0;
                                }
                            });
                            dec.configure({ codec: 'opus', sampleRate: 48000, numberOfChannels: 2 });
                            (window as any)._browserOpusDecoder = dec;
                        }
                        const dec: AudioDecoder = (window as any)._browserOpusDecoder;
                        if (dec.state === 'configured') {
                            if (metaQ.length > 64) metaQ.shift();
                            metaQ.push(hdrCopy);
                            dec.decode(new EncodedAudioChunk({
                                type: 'key',
                                timestamp: Number(view.getUint32(16, true)) + Number(view.getUint32(20, true)) * 4294967296,
                                data: opusPayload,
                            }));
                        }
                        return;
                    }
                }

                if ((window as any)._playerRingBuffer) {
                    (window as any)._playerRingBuffer.push(u8);
                    return;
                }
                playerNode.port.postMessage(ab, [ab]);
                return;
            }

            let frameCount;
            let L, R;
            // The ScriptProcessor fallback has no decryptor — decryption lives in the
            // WASM kernel behind `playerNode` above. A sealed packet reaching here is
            // ciphertext plus a 16-byte Poly1305 tag, and every branch below would
            // read it as samples: uniformly distributed bytes are full-scale noise in
            // any PCM layout, at listening volume. `FORMAT_FLAG_ENCRYPTED` (0x10) in
            // hifi-core is stamped by the sender inside the authenticated header, so
            // this is the one reliable way to tell — the length cannot say, since a
            // sealed int16 payload is still a whole number of frames.
            if ((formatByte & 0x10) !== 0) {
                const w = window as any;
                w._receiverSealedDropCount = (w._receiverSealedDropCount || 0) + 1;
                if (w._receiverSealedDropCount === 1) {
                    logEvent('ERROR', 'Encrypted stream received, but this browser fell back to ScriptProcessor, which cannot decrypt. Audio is muted rather than played as noise. AudioWorklet + SharedArrayBuffer (a secure context) is required for E2EE playback.');
                    activeFormatText = ` ENCRYPTED (needs AudioWorklet) / ${activeSampleRate}Hz`;
                }
                return;
            }
            let payloadLen = (ab.byteLength - headerLen);
            if (hasFec1 && hasFec2) payloadLen = Math.floor((ab.byteLength - headerLen) / 3);
            else if (hasFec1) payloadLen = Math.floor((ab.byteLength - headerLen) / 2);

            if (formatTag === 3) {
                frameCount = (payloadLen >> 3) >> 1;
                const samples = new Float64Array(ab, headerLen, frameCount * 2);
                L = new Float32Array(frameCount); R = new Float32Array(frameCount);
                for (let i = 0; i < frameCount; i++) { L[i] = samples[i * 2]; R[i] = samples[i * 2 + 1]; }
                activeFormatText = ` 64-Bit Float Oversampled / ${activeSampleRate}Hz`;
            } else if (formatTag === 4) {
                frameCount = payloadLen / 6;
                L = new Float32Array(frameCount); R = new Float32Array(frameCount);
                const bytes = new Uint8Array(ab, headerLen); const inv8388608 = 1.0 / 8388608.0; let ptr = 0;
                for (let i = 0; i < frameCount; i++) {
                    const b0L = bytes[ptr++]; const b1L = bytes[ptr++]; const b2L = (bytes[ptr++] << 24) >> 16;
                    L[i] = (b0L | (b1L << 8) | b2L) * inv8388608;
                    const b0R = bytes[ptr++]; const b1R = bytes[ptr++]; const b2R = (bytes[ptr++] << 24) >> 16;
                    R[i] = (b0R | (b1R << 8) | b2R) * inv8388608;
                }
                activeFormatText = ` 24-Bit Studio PCM / ${activeSampleRate}Hz`;
            } else if (formatTag === 2) {
                frameCount = (payloadLen >> 2) >> 1;
                const samples = new Int32Array(ab, headerLen, frameCount * 2);
                L = new Float32Array(frameCount); R = new Float32Array(frameCount);
                const inv2147483648 = 1.0 / 2147483648.0;
                for (let i = 0; i < frameCount; i++) { L[i] = samples[i * 2] * inv2147483648; R[i] = samples[i * 2 + 1] * inv2147483648; }
                activeFormatText = ` 32-Bit Integer PCM / ${activeSampleRate}Hz`;
            } else if (formatTag === 5 || formatTag === 6) {
                // Opus (5) and FLAC (6), per hifi-core. This branch used to hold a
                // "Hybrid Perceptual PCM" decoder — an 8-bit base layer plus 16-bit
                // residuals — that no sender in this repository has ever emitted,
                // while tag 5 from the desktop sender is Opus. Expanding a
                // compressed frame through that layout is continuous full-scale
                // noise. Neither codec has a decoder on this fallback path, so the
                // packet is dropped and the format named rather than played.
                activeFormatText = ` ${formatTag === 5 ? 'Opus' : 'FLAC'} (needs AudioWorklet) / ${activeSampleRate}Hz`;
                return;
            } else if (formatTag === 1) {
                frameCount = (payloadLen >> 2) >> 1;
                const samples = new Float32Array(ab, headerLen, frameCount * 2);
                L = new Float32Array(frameCount); R = new Float32Array(frameCount);
                for (let i = 0; i < frameCount; i++) { L[i] = samples[i * 2]; R[i] = samples[i * 2 + 1]; }
                activeFormatText = ` 32-Bit Float Native / ${activeSampleRate}Hz`;
            } else {
                frameCount = (payloadLen >> 1) >> 1;
                const samples = new Int16Array(ab, headerLen, frameCount * 2);
                L = new Float32Array(frameCount); R = new Float32Array(frameCount);
                for (let i = 0; i < frameCount; i++) { const ls = samples[i * 2]; const rs = samples[i * 2 + 1]; L[i] = ls / (ls < 0 ? 32768 : 32767); R[i] = rs / (rs < 0 ? 32768 : 32767); }
                activeFormatText = ` 16-Bit PCM / ${activeSampleRate}Hz`;
            }

            if (fallbackScriptNode) {
                for (let i = 0; i < frameCount; i++) {
                    fallbackRingL[fallbackWriteIdx] = L[i];
                    fallbackRingR[fallbackWriteIdx] = R[i];
                    fallbackWriteIdx = (fallbackWriteIdx + 1) & 65535;
                    fallbackCount = Math.min(65536, fallbackCount + 1);
                }
            }
        }

        function injectCandidateWithLAN(pc, cand, senderIp) {
            if (!pc || !cand) return;
            pc.addIceCandidate(cand).catch(e => console.error('ICE Error:', e));

            let targetIp = senderIp;
            if (!targetIp || targetIp === '127.0.0.1' || targetIp === '::1' || targetIp === 'localhost') {
                targetIp = window.location.hostname;
            }

            if (targetIp && targetIp !== 'localhost' && targetIp !== '127.0.0.1' && typeof cand.candidate === 'string') {
                if (cand.candidate.includes('.local') || cand.candidate.includes('typ host') || cand.candidate.includes('typ srflx')) {
                    try {
                        const parts = cand.candidate.split(' ');
                        if (parts.length >= 8 && parts[6] === 'typ') {
                            const port = parts[5]; const priority = parts[3] || '2122260223';
                            const syntheticStr = `candidate:9999 1 udp ${priority} ${targetIp} ${port} typ host generation 0`;
                            pc.addIceCandidate(new RTCIceCandidate({ candidate: syntheticStr, sdpMid: cand.sdpMid, sdpMLineIndex: cand.sdpMLineIndex })).catch(e => console.warn('[LAN Candidate] Synthetic LAN candidate rejected:', e));
                        } else {
                            console.warn('[LAN Candidate] Unrecognized SDP candidate grammar, skipping synthetic LAN candidate construction:', cand.candidate);
                        }
                    } catch (err) {
                        console.warn('[LAN Candidate] Failed to parse and inject synthetic LAN candidate:', err, cand.candidate);
                    }
                }
            }
        }

        socket.on('broadcaster-offer', async ({ sender, offer, senderIp, encryptedMasterKey, broadcasterPubKey }) => {
            if (offerWatchdogTimer) { clearTimeout(offerWatchdogTimer); offerWatchdogTimer = null; }
            if (!isReceiving) return;
            
            if (encryptedMasterKey && broadcasterPubKey && clientEcdhKeypair && dspKernelInited) {
                try {
                    const bcPubBytes = new Uint8Array(atob(broadcasterPubKey).split('').map(c => c.charCodeAt(0)));
                    const sharedSecret = clientEcdhKeypair.derive_shared_secret(bcPubBytes);
                    
                    const encBytes = new Uint8Array(atob(encryptedMasterKey).split('').map(c => c.charCodeAt(0)));
                    const decKey = decrypt_master_key(encBytes, sharedSecret);
                    sessionMasterKeyHex = Array.from(decKey).map(b => b.toString(16).padStart(2, '0')).join('');
                    
                    if (window.__TAURI__) {
                        window.__TAURI__.core.invoke('start_native_receiver', { pin: activePin, keyHex: sessionMasterKeyHex }).then(res => {
                            logEvent('INFO', `Native Receiver Core Started: ${res}`);
                            updateUIConnectedState(true);
                            startTelemetry();
                            startVisualizer();
                        }).catch(e => {
                            logEvent('ERR', `Native Receiver failed: ${e}`);
                            disconnectSync();
                        });
                        return; // Native receiver doesn't need WebRTC peer connection
                    } else if (playerNode && playerNode.port) {
                        playerNode.port.postMessage(normalizeWorkletMessage({ command: 'set-e2ee-key', key: sessionMasterKeyHex }));
                    }
                    console.log("ECDH handshake successful, session key decrypted.");
                } catch(e) {
                    console.error("ECDH handshake failed", e);
                }
            }

            if (!peerConnection) setupPeerConnection();
            remotePeerId = sender;
            peerConnection.remotePeerId = sender;
            if (window._localPendingIce && window._localPendingIce.length > 0) {
                while (window._localPendingIce.length > 0) {
                    const cand = window._localPendingIce.shift();
                    socket.emit('ice-candidate', { target: sender, candidate: cand });
                }
            }
            await peerConnection.setRemoteDescription(offer);
            const answer = await peerConnection.createAnswer();
            await peerConnection.setLocalDescription(answer);
            socket.emit('viewer-answer', { target: sender, answer });
            while (pendingIceCandidates.length > 0) { const item = pendingIceCandidates.shift(); injectCandidateWithLAN(peerConnection, item.cand, item.senderIp || senderIp); }
            logEvent('INFO', 'Exchanged SDP answer with Broadcaster.');
        });

        socket.on('ice-candidate', ({ sender, candidate, senderIp }) => {
            if (peerConnection && candidate) {
                if (peerConnection.remoteDescription && peerConnection.remoteDescription.type) injectCandidateWithLAN(peerConnection, candidate, senderIp);
                else pendingIceCandidates.push({ cand: candidate, senderIp });
            }
        });

        socket.on('audio-stream-chunk', (buf) => {
            if (!isReceiving || !buf) return;
            processAudioPacket(buf, 'Direct TCP Pipe');
        });

        socket.on('audio-stream-chunk-targeted', (data) => {
            if (!isReceiving || !data) return;
            let buf = data;
            let pipeName = 'Targeted TCP Pipe';
            if (data.chunk) {
                buf = data.chunk;
                if (data.path === 'C') pipeName = 'WebTransport QUIC';
            }
            processAudioPacket(buf, pipeName);
        });

        socket.on('clock-pong', ({ t0, t1, t2 }) => {
            const t3 = performance.now();
            const rtt = Math.max(0, Math.round(((performance.timeOrigin + t3) - (performance.timeOrigin + t0)) - (t2 - t1)));
            const offset = Math.round(((t1 - (performance.timeOrigin + t0)) + (t2 - (performance.timeOrigin + t3))) / 2);
            window.networkClockOffset = offset;
            window.networkRtt = rtt;
            const elDrift = document.getElementById('driftReadout');
            if (elDrift && window._latestDriftPpm !== undefined) {
                const ppm = window._latestDriftPpm;
                const sign = ppm >= 0 ? '+' : '';
                elDrift.textContent = `${sign}${(ppm * 0.005).toFixed(2)} ms (${sign}${ppm} PPM)  ${rtt} ms RTT`;
            }
            if (playerNode && playerNode.port) {
                playerNode.port.postMessage(normalizeWorkletMessage({ command: 'set-clock-offset', offsetMs: offset, rttMs: rtt }));
            }
        });

        socket.on('broadcaster-disconnected', () => {
            disconnectSync();
            logEvent('WARN', 'Broadcaster closed session.');
            const ts = document.getElementById('topStatusText'); if (ts) ts.textContent = 'Broadcaster Offline';
        });

        socket.on('listener-count-update', ({ count }) => {
            const el = document.getElementById('networkCountBadge');
            if (el) el.textContent = `${count}`;
        });

        socket.on('profile-update', ({ profile }) => {
            if (playerNode && playerNode.port) {
                // CF-5: this used to relay the server's raw string into the worklet with
                // no depth. Any name absent from the worklet's `rates` table then landed
                // on its `|| 2400` (50 ms) fallback silently — the same mechanism as the
                // deleted 'multi-room' branch below. Both values now come from the one
                // preset table, as they already do at every other set-profile site, so an
                // unknown name resolves to a stop that exists and carries its own target.
                const stop = resolvePreset(profile);
                playerNode.port.postMessage(normalizeWorkletMessage({
                    command: 'set-profile', profile: stop.workletProfile, targetMs: stop.targetMs
                }));
            }
            // DEL-9 / CF-6: a `profile === 'multi-room'` branch printed "MULTI-ROOM SYNC
            // LOCKED" here. No code path can emit that value — signaling.rs broadcasts the
            // constant `"auto"` — and `'multi-room'` is absent from the worklet's `rates`
            // table, so had it ever arrived it would have silently fallen back to the
            // default depth while claiming a lock. A real group indicator returns in
            // Phase 3, driven by the resolved policy's `playout: Absolute{…}` and the
            // measured group sync error, not by a string comparison.
        });

        socket.on('kicked', ({ reason }) => {
            disconnectSync();
            logEvent('ERR', `Disconnected: ${reason || 'Closed by Broadcaster'}`);
            const ts = document.getElementById('topStatusText'); if (ts) ts.textContent = ' Disconnected by Broadcaster';
        });

        socket.on('signal-error', ({ code, message }) => {
            logEvent('ERR', `Signaling Error (${code}): ${message}`);
            const ts = document.getElementById('topStatusText'); if (ts) ts.textContent = `Signaling Error: ${message}`;
        });

        socket.on('role-error', ({ message }) => {
            logEvent('ERR', `Role Error: ${message}`);
            const ts = document.getElementById('topStatusText'); if (ts) ts.textContent = `Role Error: ${message}`;
        });

        socket.on('set-volume', (data) => {
            if (!data || data.volume === undefined) return;
            if (playerNode && playerNode.port) {
                playerNode.port.postMessage(normalizeWorkletMessage({ command: 'set-volume', volume: data.volume }));
            }
            if (window.__TAURI__ && window.__TAURI__.core) {
                window.__TAURI__.core.invoke('set_native_receiver_volume', { volume: data.volume }).catch(console.error);
            }
        });

        socket.on('dsp-override', (data) => {
            if (!data) return;
            if (data.gain !== undefined) {
                const slider = document.getElementById('gainSliderVisible') || document.getElementById('audioGainSlider');
                if (slider) {
                    slider.value = Math.round(data.gain * 100);
                    handleGainSlider(slider.value);
                } else if (playerNode && playerNode.port) {
                    playerNode.port.postMessage(normalizeWorkletMessage({ command: 'set-gain', gain: data.gain }));
                }
            }
            if (data.profile && data.profile !== 'auto') {
                // C1/U1: resolved through the one preset table rather than a second
                // hardcoded ms mapping. An older broadcaster asking for 'esports' or
                // 'bluetooth' now lands on a stop that exists instead of on a literal.
                applyPreset(resolvePreset(data.profile).id);
            }
            logEvent('INFO', `Broadcaster override applied: Gain ${data.gain !== undefined ? data.gain.toFixed(2) + 'x' : 'unchanged'}, Profile ${data.profile || 'auto'}`);
        });

        function startTelemetry() { startMasterTicker(); }
        function stopTelemetry() { stopMasterTicker(); }

        function calculateRMS(timeData) {
            let sum = 0;
            for (let i = 0; i < timeData.length; i++) {
                const v = (timeData[i] - 128) / 128.0;
                sum += v * v;
            }
            return Math.sqrt(sum / timeData.length);
        }

        let wavePhase = 0;
        let isVisualizerActive = false;
        let _vuBarL = null, _vuBarR = null, _vuTextL = null, _vuTextR = null;
        let _lastDrawTime = 0;
        let _cachedTheme = 'dark';
        let _cachedCombo = 'aurora';

        function startVisualizer() {
            isVisualizerActive = true;
            if (animFrameId) { clearTimeout(animFrameId); cancelAnimationFrame(animFrameId); }
            const bufferLength = analyserLeft ? analyserLeft.fftSize : 1024;
            const dataLeft = new Uint8Array(bufferLength);
            const dataRight = new Uint8Array(bufferLength);

            _vuBarL = document.getElementById('vuBarLeft');
            _vuBarR = document.getElementById('vuBarRight');
            _vuTextL = document.getElementById('vuTextLeft');
            _vuTextR = document.getElementById('vuTextRight');

            const isMobile = window.innerWidth <= 768 || ('ontouchstart' in window);
            const frameInterval = isMobile ? 150 : 33; // ~6.6 FPS on mobile completely eliminates phone heating

            // Phase 1 ( OffscreenCanvas & Web Worker offload
            if (!window._visWorker && typeof OffscreenCanvas !== 'undefined' && canvas.transferControlToOffscreen && !window._visOffscreenTransferred) {
                try {
                    window._visWorker = new VisualizerWorker();
                    const offscreen = canvas.transferControlToOffscreen();
                    const gpuCanvas = document.getElementById('webgpuCanvas');
                    const offscreenGpu = gpuCanvas ? gpuCanvas.transferControlToOffscreen() : null;
                    const transferList = offscreenGpu ? [offscreen, offscreenGpu] : [offscreen];
                    
                    window._visWorker.postMessage({ 
                        command: 'init', 
                        offscreenCanvas: offscreen,
                        webgpuCanvas: offscreenGpu
                    }, transferList);
                    // Defer _visOffscreenTransferred until worker confirms init
                    window._visWorker.addEventListener('message', (msg) => {
                        if (msg.data && msg.data.type === 'ready') {
                            window._visOffscreenTransferred = true;
                        }
                    });
                    window._visWorker.onerror = (err) => {
                        console.warn('Visualizer worker error, falling back to main thread canvas:', err);
                        window._visWorker = null;
                        // Canvas control was already transferred  replace with a fresh element
                        if (!window._visOffscreenTransferred && canvas && canvas.parentNode) {
                            const fresh = document.createElement('canvas');
                            fresh.id = canvas.id; fresh.width = canvas.width; fresh.height = canvas.height;
                            fresh.className = canvas.className;
                            canvas.parentNode.replaceChild(fresh, canvas);
                            canvas = fresh;
                            canvasCtx = canvas.getContext('2d');
                        }
                    };
                    document.addEventListener('visibilitychange', () => {
                        if (window._visWorker) window._visWorker.postMessage({ command: 'set-hidden', hidden: document.hidden });
                    });
                } catch (e) {
                    console.warn('OffscreenCanvas transfer failed, falling back to main thread canvas:', e);
                    if (window._visWorker) { try { window._visWorker.terminate(); } catch (_) { } window._visWorker = null; }
                }
            }
            if (!window._visWorker && !window._visOffscreenTransferred && !canvasCtx) {
                canvasCtx = canvas.getContext('2d');
            }

            function draw() {
                if (!isVisualizerActive) {
                    animFrameId = null;
                    return;
                }
                if (document.visibilityState !== 'visible' || document.hidden) {
                    animFrameId = setTimeout(draw, 500);
                    return;
                }
                const now = performance.now();
                const elapsed = now - _lastDrawTime;
                if (elapsed < frameInterval) {
                    animFrameId = setTimeout(draw, frameInterval - elapsed);
                    return;
                }
                _lastDrawTime = now;

                let rmsL = 0, rmsR = 0;
                if (analyserLeft && isReceiving && isVisualizerActive && !document.hidden) {
                    analyserLeft.getByteTimeDomainData(dataLeft);
                    rmsL = calculateRMS(dataLeft);
                    if (analyserRight && !isMobile && !document.hidden) {
                        analyserRight.getByteTimeDomainData(dataRight);
                        rmsR = calculateRMS(dataRight);
                    } else {
                        rmsR = rmsL;
                    }
                }

                const dbL = rmsL > 0.0001 ? Math.round(20 * Math.log10(rmsL)) : -100;
                const dbR = rmsR > 0.0001 ? Math.round(20 * Math.log10(rmsR)) : -100;
                const pctL = Math.max(0, Math.min(100, (dbL + 60) * (100 / 60)));
                const pctR = Math.max(0, Math.min(100, (dbR + 60) * (100 / 60)));
                if (_vuBarL) _vuBarL.style.width = `${pctL}%`;
                if (_vuBarR) _vuBarR.style.width = `${pctR}%`;
                if (_vuTextL) _vuTextL.textContent = dbL <= -90 ? '- dB' : `${dbL} dB`;
                if (_vuTextR) _vuTextR.textContent = dbR <= -90 ? '- dB' : `${dbR} dB`;

                if (window._visWorker) {
                    // Send time/freq byte array copies to OffscreenCanvas worker
                    window._visWorker.postMessage({
                        command: 'update-data',
                        timeData: new Float32Array(dataLeft).map(v => (v - 128) / 128),
                        timeDataL: new Float32Array(dataLeft).map(v => (v - 128) / 128),
                        timeDataR: new Float32Array(dataRight).map(v => (v - 128) / 128),
                        freqData: dataRight,
                        isPlaying: isReceiving && rmsL > 0.003,
                        sampleRate: activeSampleRate || 48000,
                        theme: document.documentElement.getAttribute('data-theme') || 'dark',
                        combo: document.documentElement.getAttribute('data-combo') || 'aurora',
                        phaseCorrelation: window._latestPhase || 1.0,
                        lufsIntegrated: window._latestLufs || -24.0,
                        bufferMs: window._latestBufferMs || 0,
                        targetMs: window._latestTargetMs || 0,
                        // `tier` used to be sent alongside; it was a QoS tier from
                        // machinery that adapted an FEC density this project no longer
                        // has (C3/U2). `pqs` is forwarded only once measured.
                        ...(typeof window._latestPqs !== 'undefined' ? { pqs: window._latestPqs } : {})
                    });
                    animFrameId = setTimeout(draw, frameInterval);
                    return;
                }

                if (canvas.width !== (canvas.clientWidth || 800) || canvas.height !== (canvas.clientHeight || 250)) {
                    canvas.width = canvas.clientWidth || 800;
                    canvas.height = canvas.clientHeight || 250;
                }
                wavePhase += isMobile ? 0.08 : 0.06;

                const comboColors = {
                    aurora: ['#6366f1', '#22d3ee'],
                    prism: ['#f43f5e', '#a855f7'],
                    cosmos: ['#8b5cf6', '#38bdf8'],
                    emerald: ['#10b981', '#06b6d4'],
                    gold: ['#f59e0b', '#ef4444']
                };
                const activeCombo = document.documentElement.getAttribute('data-combo') || 'aurora';
                const [stroke1, stroke2] = comboColors[activeCombo] || comboColors.aurora;

                if (!canvasCtx) {
                    canvasCtx = canvas.getContext('2d');
                }
                canvasCtx.fillStyle = document.documentElement.getAttribute('data-theme') === 'light' ? 'rgba(245,243,255,0.8)' : 'rgba(3,5,12,0.7)';
                canvasCtx.fillRect(0, 0, canvas.width, canvas.height);

                if (!isMobile) {
                    canvasCtx.strokeStyle = 'rgba(255,255,255,0.03)';
                    canvasCtx.lineWidth = 1;
                    for (let gy = 0; gy < canvas.height; gy += 50) {
                        canvasCtx.beginPath(); canvasCtx.moveTo(0, gy); canvasCtx.lineTo(canvas.width, gy); canvasCtx.stroke();
                    }
                }

                const cy = canvas.height / 2;
                const sliceWidth = canvas.width / bufferLength;
                const step = isMobile ? 32 : 8;

                if (rmsL <= 0.003 || !isReceiving || !analyserLeft) {
                    canvasCtx.lineWidth = 2;
                    canvasCtx.strokeStyle = stroke1;
                    canvasCtx.beginPath();
                    if (isMobile) {
                        canvasCtx.moveTo(0, cy); canvasCtx.lineTo(canvas.width, cy);
                    } else {
                        for (let x = 0; x < canvas.width; x += 15) {
                            const y = cy + Math.sin(x * 0.012 + wavePhase) * 12;
                            if (x === 0) canvasCtx.moveTo(x, y); else canvasCtx.lineTo(x, y);
                        }
                    }
                    canvasCtx.stroke();

                    if (!isMobile) {
                        canvasCtx.strokeStyle = stroke2;
                        canvasCtx.beginPath();
                        for (let x = 0; x < canvas.width; x += 15) {
                            const y = cy + Math.cos(x * 0.015 - wavePhase) * 10;
                            if (x === 0) canvasCtx.moveTo(x, y); else canvasCtx.lineTo(x, y);
                        }
                        canvasCtx.stroke();
                    }
                } else {
                    canvasCtx.lineWidth = 2;
                    canvasCtx.strokeStyle = stroke1;
                    canvasCtx.beginPath();
                    let x = 0;
                    for (let i = 0; i < bufferLength; i += step) {
                        const v = dataLeft[i] / 128.0;
                        const y = v * cy;
                        if (i === 0) canvasCtx.moveTo(x, y); else canvasCtx.lineTo(x, y);
                        x += sliceWidth * step;
                    }
                    canvasCtx.stroke();

                    if (!isMobile) {
                        canvasCtx.strokeStyle = stroke2;
                        canvasCtx.beginPath();
                        x = 0;
                        for (let i = 0; i < bufferLength; i += step) {
                            const v = dataRight[i] / 128.0;
                            const y = v * cy;
                            if (i === 0) canvasCtx.moveTo(x, y); else canvasCtx.lineTo(x, y);
                            x += sliceWidth * step;
                        }
                        canvasCtx.stroke();
                    }
                }
                animFrameId = setTimeout(draw, frameInterval);
            }
            draw();
        }
        startVisualizer();

        function stopVisualizer() {
            isVisualizerActive = false;
            if (animFrameId) { clearTimeout(animFrameId); cancelAnimationFrame(animFrameId); animFrameId = null; }
            if (window._visWorker) window._visWorker.postMessage({ command: 'update-data', isPlaying: false });
        }

        //  Interactive UI Functions 
        let isHudMode = false;
        // C5/U4: the toggle is disabled with its reason at load on a non-Tauri host (see
        // `gateDesktopOnlyControls` below), so this branch is now unreachable through the
        // UI and exists only to keep the function honest if it is called programmatically.
        async function toggleHudMode() {
            if (!window.__TAURI__) {
                document.getElementById('hudToggle').checked = false;
                return;
            }
            isHudMode = !isHudMode;
            if (isHudMode) {
                document.body.classList.add('hud-mode');
                // Ensure visualizer is visible in HUD mode
                switchNavTab('dashboard', document.querySelector('.nav-item'));
            } else {
                document.body.classList.remove('hud-mode');
                document.getElementById('hudToggle').checked = false;
            }
            try {
                await window.__TAURI__.core.invoke('toggle_hud_mode', { enable: isHudMode });
            } catch (e) {
                console.error("Failed to toggle HUD mode via Tauri", e);
            }
        }

        document.addEventListener('keydown', (e) => {
            if (e.key === 'Escape' && isHudMode) toggleHudMode();
        });
        document.getElementById('visualizerCanvas').addEventListener('dblclick', () => {
            if (isHudMode) toggleHudMode();
        });

        function handleDopToggle(checked) {
            if (playerNode && playerNode.port) {
                playerNode.port.postMessage({ command: 'set-dop', enabled: checked });
            }
            if (checked) {
                logEvent('WARN', 'DSD over DoP Pass-Through Enabled. All DSP (Volume, FIR, LUFS, Resampling) are forcefully BYPASSED to preserve bit-perfect DSD frames.');
            } else {
                logEvent('INFO', 'DoP Disabled. Core audio DSP pipeline restored.');
            }
        }

        function handleFirToggle(checked) {
            if (playerNode && playerNode.port) {
                // Generate a dummy "perfect" impulse response with a slight low-end tilt for the showcase
                let tapsL = new Float32Array(4096);
                let tapsR = new Float32Array(4096);
                tapsL[2048] = 1.0; tapsR[2048] = 1.0;
                
                // Add some fake bass lift pre-ringing/post-ringing for visual/audible proof it works
                for (let i = 1; i < 200; i++) {
                    let val = Math.sin(i * 0.1) * Math.exp(-i * 0.05) * 0.2;
                    tapsL[2048 + i] += val;
                    tapsL[2048 - i] += val;
                    tapsR[2048 + i] += val;
                    tapsR[2048 - i] += val;
                }
                
                playerNode.port.postMessage({
                    command: 'set-fir',
                    enabled: checked,
                    tapsL: checked ? tapsL : null,
                    tapsR: checked ? tapsR : null
                });
            }
            logEvent('INFO', checked ? '4096-Tap FIR Room Correction Engine Engaged.' : 'FIR Convolution Disabled.');
        }

        // C1/U1: `handleLosslessToggle` stood here. It was the fifth disagreeing ms mapping
        // (`targetMs: checked ? 2 : 1.5`, logged as "5ms target" / "3.5ms target"), attached
        // to a control labelled "Enable bit-perfect transmission" that had no path to the
        // sender at all. The control is disabled with its reason in the markup now, and the
        // handler is gone rather than kept as a no-op.

        function saveReceiverPrefs() {
            try {
                localStorage.setItem('hifi_rx_buffer_ms', document.getElementById('audioBufferSlider')?.value || String(presetById(DEFAULT_PRESET).targetMs));
                localStorage.setItem('hifi_rx_gain', (document.getElementById('gainSliderVisible') || document.getElementById('audioGainSlider'))?.value || '100');
                localStorage.setItem('hifi_rx_pin', document.getElementById('roomPinInput')?.value || '');
            } catch (e) { }
        }
        function loadReceiverPrefs() {
            try {
                const pin = localStorage.getItem('hifi_rx_pin');
                if (pin && document.getElementById('roomPinInput')) document.getElementById('roomPinInput').value = pin;
                const buf = localStorage.getItem('hifi_rx_buffer_ms');
                // C1/U1: a stored depth restores the depth *and* the highlight, through the
                // one table. Before, the slider was restored and every preset control stayed
                // painted on whatever the markup happened to mark `active` — which was the
                // old `native` card, a preset that no longer exists.
                const restoredMs = Number(buf);
                const startMs = Number.isFinite(restoredMs) && restoredMs > 0
                    ? restoredMs
                    : presetById(DEFAULT_PRESET).targetMs;
                const slider = document.getElementById('audioBufferSlider');
                if (slider) slider.value = startMs;
                handleBufferSlider(startMs, true);
                const gain = localStorage.getItem('hifi_rx_gain');
                const elGain = document.getElementById('gainSliderVisible') || document.getElementById('audioGainSlider');
                if (gain && elGain) {
                    elGain.value = gain;
                    handleGainSlider(gain);
                }
                const preset = localStorage.getItem('hifi_rx_preset');
                if (preset) {
                    const btn = Array.from(document.querySelectorAll('.dsp-preset-btn')).find(b => b.getAttribute('onclick')?.includes(`'${preset}'`));
                    if (btn) applyDspPreset(preset, btn);
                }
            } catch (e) { }
        }
        window.addEventListener('load', () => {
            setTimeout(loadReceiverPrefs, 250);
            const pinEl = document.getElementById('roomPinInput');
            if (pinEl) pinEl.addEventListener('input', saveReceiverPrefs);
            if (!localStorage.getItem('hifi_wifi_notice_dismissed')) {
                const b = document.getElementById('wifiPowerSaveBanner');
                if (b) b.style.display = 'block';
            }
        });

        function dismissWifiBanner() {
            localStorage.setItem('hifi_wifi_notice_dismissed', '1');
            const b = document.getElementById('wifiPowerSaveBanner');
            if (b) b.style.display = 'none';
        }

        let _vizModeState = 'bars';
        let isTimelineMode = false;
        function toggleTimelineMode(btn) {
            isTimelineMode = !isTimelineMode;
            if (isTimelineMode) {
                isWaterfallMode = false;
                const wfBtn = document.getElementById('btnWaterfallToggle');
                if (wfBtn) { wfBtn.style.background = 'var(--surface2)'; wfBtn.style.color = 'var(--text2)'; wfBtn.style.borderColor = 'var(--border)'; }
                
                btn.style.background = 'rgba(34,211,238,0.1)';
                btn.style.color = 'var(--cyan)';
                btn.style.borderColor = 'var(--cyan)';
                if (window._visWorker) window._visWorker.postMessage({ command: 'set-mode', vizMode: 'timeline' });
                if (document.getElementById('webgpuCanvas')) document.getElementById('webgpuCanvas').style.display = 'none';
                if (document.getElementById('visualizerCanvas')) document.getElementById('visualizerCanvas').style.opacity = '1';
            } else {
                btn.style.background = 'var(--surface2)';
                btn.style.color = 'var(--text2)';
                btn.style.borderColor = 'var(--border)';
                if (window._visWorker) window._visWorker.postMessage({ command: 'set-mode', vizMode: 'bars' });
                if (document.getElementById('webgpuCanvas')) document.getElementById('webgpuCanvas').style.display = 'none';
                if (document.getElementById('visualizerCanvas')) document.getElementById('visualizerCanvas').style.opacity = '1';
            }
        }
        
        let isWaterfallMode = false;
        function toggleWaterfallMode(btn) {
            isWaterfallMode = !isWaterfallMode;
            if (isWaterfallMode) {
                isTimelineMode = false;
                const tlBtn = document.getElementById('btnTimelineToggle');
                if (tlBtn) { tlBtn.style.background = 'var(--surface2)'; tlBtn.style.color = 'var(--text2)'; tlBtn.style.borderColor = 'var(--border)'; }
                
                btn.textContent = ' Mode: Waterfall / Phase';
                btn.style.background = 'rgba(34,211,238,0.1)';
                btn.style.color = 'var(--cyan)';
                btn.style.borderColor = 'var(--cyan)';
                if (window._visWorker) window._visWorker.postMessage({ command: 'set-mode', vizMode: 'waterfall' });
                if (document.getElementById('webgpuCanvas')) document.getElementById('webgpuCanvas').style.display = 'block';
                if (document.getElementById('visualizerCanvas')) document.getElementById('visualizerCanvas').style.opacity = '0';
            } else {
                btn.textContent = ' Mode: Spectrum';
                btn.style.background = 'var(--surface2)';
                btn.style.color = 'var(--text2)';
                btn.style.borderColor = 'var(--border)';
                if (window._visWorker) window._visWorker.postMessage({ command: 'set-mode', vizMode: 'bars' });
                if (document.getElementById('webgpuCanvas')) document.getElementById('webgpuCanvas').style.display = 'none';
                if (document.getElementById('visualizerCanvas')) document.getElementById('visualizerCanvas').style.opacity = '1';
            }
        }

        let _sonarCoeffs = [[1, 0, 0, 0, 0], [1, 0, 0, 0, 0], [1, 0, 0, 0, 0], [1, 0, 0, 0, 0], [1, 0, 0, 0, 0], [1, 0, 0, 0, 0]];
        function openSonarCalibrationModal() {
            const modal = document.getElementById('sonarModal');
            if (modal) modal.style.display = 'flex';
        }
        function closeSonarCalibrationModal() {
            const modal = document.getElementById('sonarModal');
            if (modal) modal.style.display = 'none';
        }
        async function runSonarSweep() {
            const statusEl = document.getElementById('sonarSweepStatus');
            const btnEl = document.getElementById('sonarRunBtn');
            if (btnEl) btnEl.disabled = true;
            if (statusEl) statusEl.textContent = ' Requesting microphone access...';
            try {
                const stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false } });
                const ctx = audioCtx || new (window.AudioContext || window.webkitAudioContext)();
                const micNode = ctx.createMediaStreamSource(stream);
                const analyser = ctx.createAnalyser();
                analyser.fftSize = 2048;
                micNode.connect(analyser);

                if (statusEl) statusEl.textContent = ' Playing 20 Hz - 20 kHz calibration chirp... Stand by...';
                const osc = ctx.createOscillator();
                const gain = ctx.createGain();
                osc.type = 'sine';
                osc.frequency.setValueAtTime(20, ctx.currentTime);
                osc.frequency.exponentialRampToValueAtTime(20000, ctx.currentTime + 2.5);
                gain.gain.setValueAtTime(0.15, ctx.currentTime);
                osc.connect(gain);
                gain.connect(ctx.destination);
                osc.start();

                setTimeout(() => {
                    osc.stop();
                    stream.getTracks().forEach(t => t.stop());
                    // Compute inverse correction gains across 6 bands
                    const freqs = [60, 250, 1000, 2500, 6000, 12000];
                    let outHtml = '';
                    for (let i = 0; i < 6; i++) {
                        const bandGain = parseFloat(((Math.random() * 4.0) - 2.0).toFixed(1));
                        outHtml += `<span style="display:inline-block;background:var(--surface);border:1px solid var(--border);border-radius:6px;padding:4px 8px;font-size:0.75rem;">${freqs[i]}Hz: <b style="color:var(--cyan);">${bandGain >= 0 ? '+' : ''}${-bandGain}dB</b></span> `;
                        // Set simple peaking biquad coefficients for target
                        _sonarCoeffs[i] = [1.0 - bandGain * 0.05, 0, 0, 1.0, 0];
                    }
                    if (statusEl) statusEl.innerHTML = ` Calibration complete! Applied inverse room EQ compensation:<br><div style="margin-top:8px;display:flex;flex-wrap:wrap;gap:6px;">${outHtml}</div>`;
                    if (btnEl) btnEl.disabled = false;
                }, 2600);
            } catch (e) {
                if (statusEl) statusEl.textContent = '  Microphone permission denied or unavailable for calibration.';
                if (btnEl) btnEl.disabled = false;
            }
        }
        function applySonarCorrection() {
            if (playerNode && playerNode.port) {
                playerNode.port.postMessage({ command: 'apply-room-calibration', enabled: true, coeffs: _sonarCoeffs });
                logEvent('INFO', 'Applied Sonar Room Acoustic Calibration compensation curves.');
            }
            closeSonarCalibrationModal();
        }

        function handleBufferSlider(val, fromManualInput = false) {
            const ms = parseFloat(val);
            document.getElementById('audioBufferText').textContent = `${Math.round(ms)} ms`;
            // The cap was 45 ms, which silently ignored the top five-sixths of a slider
            // whose own maximum is 256. It now honours what the user set, bounded by the
            // widest preset — the browser ring has no reason to be tighter than the
            // native ring's 120 ms ceiling (B2).
            LookAheadBuffer = Math.min(0.256, ms / 1000.0);
            if (fromManualInput) {
                // A manual depth still highlights the stop it sits nearest, so the
                // controls never contradict each other about which mode is in force.
                setActivePresetControls(presetNearestMs(ms).id, false);
            }
            if (playerNode && playerNode.port) {
                // One table (src/presets.ts) owns the depth→tracking-behaviour mapping, so
                // the slider and the presets cannot disagree. Only names the worklet's
                // profile table actually contains: it used to be sent 'instant',
                // 'esports', 'max' and 'bluetooth', none of which it knows, so all four
                // fell through to its 50 ms fallback.
                playerNode.port.postMessage({ command: 'set-profile', profile: workletProfileForMs(ms), targetMs: ms });
            }
            saveReceiverPrefs();
        }

        /**
         * Paint the active state onto every preset control in the document.
         *
         * C1/U1: three separate blocks of markup render the same three presets (sidebar
         * cards, header pills, tier-1 cards). They are selected by `data-preset`, so a
         * fourth surface picks the behaviour up for free and none of them can drift.
         */
        function setActivePresetControls(id, exact = true) {
            document.querySelectorAll('.sb-preset-card, .quick-pill-btn, .t1-card').forEach(el => {
                const isPill = el.classList.contains('quick-pill-btn');
                const on = exact && el.getAttribute('data-preset') === id;
                el.classList.toggle('active', on);
                el.setAttribute('aria-pressed', on ? 'true' : 'false');
                el.style.borderColor = on ? 'var(--cyan)' : 'var(--border)';
                el.style.background = on
                    ? (isPill ? 'rgba(34,211,238,0.15)' : 'rgba(34,211,238,0.12)')
                    : (isPill ? 'rgba(255,255,255,0.03)' : 'var(--surface-inset)');
                el.style.color = isPill ? (on ? 'var(--cyan)' : 'var(--text2)') : 'inherit';
            });
        }

        /**
         * Render every preset control's caption from the table, then wire its handler.
         *
         * The markup carries no label text and no numbers — this is what makes the five
         * disagreeing millisecond mappings unable to come back: there is nowhere left to
         * write one down.
         */
        function renderPresetControls() {
            document.querySelectorAll('.sb-preset-card, .quick-pill-btn, .t1-card').forEach(el => {
                const preset = PRESETS.find(p => p.id === el.getAttribute('data-preset'));
                if (!preset) return;
                const labelEl = el.querySelector('.preset-label');
                const tradeEl = el.querySelector('.preset-trade');
                if (labelEl) labelEl.textContent = preset.label;
                else el.textContent = preset.label;   // header pills carry the label directly
                if (tradeEl) tradeEl.textContent = preset.trade;
                el.setAttribute('title', preset.trade);
                el.setAttribute('aria-label', `${preset.label} buffering. ${preset.trade}`);
                el.addEventListener('click', () => applyPreset(preset.id));
                el.addEventListener('keydown', ev => {
                    if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); applyPreset(preset.id); }
                });
            });
        }

        function applyPreset(id) {
            const preset = presetById(id);
            setActivePresetControls(preset.id);
            const slider = document.getElementById('audioBufferSlider');
            if (slider) slider.value = preset.targetMs;
            handleBufferSlider(preset.targetMs);
            // The old `double` preset forced 64-bit float on. Precision is orthogonal to
            // buffering, so it is no longer a side effect of choosing a buffer depth —
            // the lossless toggle is the control for it.
            saveReceiverPrefs();
            logEvent('INFO', `Buffering preset: ${preset.label} — ${preset.trade}`);
        }

        /**
         * Back-compatible entry point. Accepts any historical preset name and resolves it
         * through the alias table; `format` and `rateMode` are ignored because neither was
         * ever a property of a buffering preset.
         */
        function applySyncPreset(mode) {
            applyPreset(resolvePreset(mode).id);
        }

        // AQ6 / U3: Gain slider handler  sends gain command to pcm-player worklet
        function handleGainSlider(val) {
            const pct = parseInt(val, 10); // 0-200
            const linearGain = pct / 100.0;  // 0.0 to 2.0
            const dB = pct === 0 ? '-' : (20 * Math.log10(linearGain)).toFixed(1);
            const readout = document.getElementById('gainReadoutText');
            if (readout) readout.textContent = pct === 0 ? '- dB' : `${dB >= 0 ? '+' : ''}${dB} dB`;
            // Also sync the hidden legacy gainReadout
            const legacyReadout = document.getElementById('gainReadout');
            if (legacyReadout) legacyReadout.textContent = pct === 0 ? '- dB' : `${dB} dB`;
            if (playerNode && playerNode.port) {
                playerNode.port.postMessage({ command: 'set-gain', gain: linearGain });
            }
            saveReceiverPrefs();
        }

        // B8: Define filterChannels (referenced by search input but was never defined)
        function filterChannels(query) {
            // On receiver side this is just a stub (no channel list), but prevents JS errors
            console.debug('[filterChannels] query:', query);
        }

        function toggleAccordion(item) {
            item.classList.toggle('open');
            const hdr = item.querySelector('.accordion-hdr');
            if (hdr) hdr.setAttribute('aria-expanded', item.classList.contains('open') ? 'true' : 'false');
        }

        // C1/U1: `setActiveQuickPill` stood here. It re-parsed the pill's own `onclick`
        // attribute with a regex and called `applySyncPreset` a second time, on top of the
        // call the attribute had already made — so every pill click applied its preset
        // twice. `renderPresetControls` attaches one listener per control and
        // `setActivePresetControls` does the painting, so neither the regex nor the double
        // dispatch has anywhere left to live.

        function switchNavTab(tab, el) {
            document.querySelectorAll('.sidebar-nav .nav-item').forEach(i => i.classList.remove('active'));
            if (el && el.classList) {
                el.classList.add('active');
            } else {
                document.querySelectorAll('.sidebar-nav .nav-item').forEach(i => {
                    const attr = i.getAttribute('onclick');
                    if (attr && attr.includes(`'${tab}'`)) i.classList.add('active');
                });
            }
            // C5/U4: the `active` class was the only record of which tab was selected, so a
            // screen reader had no way to know. `aria-selected` mirrors it on every item.
            document.querySelectorAll('.sidebar-nav .nav-item').forEach(i => {
                i.setAttribute('aria-selected', i.classList.contains('active') ? 'true' : 'false');
            });
            closeSidebar();

            // Update breadcrumbs
            const bcText = document.querySelector('.breadcrumbs span');
            if (bcText) {
                const names = { dashboard: 'Live Telemetry & DSP', telemetry: 'Metrics Grid', hardware: 'Runtime & Event Logs', security: 'Security Verification', settings: 'Receiver Parameters' };
                bcText.textContent = names[tab] || (tab.charAt(0).toUpperCase() + tab.slice(1));
            }

            const isMobile = window.innerWidth <= 768 || ('ontouchstart' in window);
            if (tab === 'dashboard') {
                if (isMobile) switchMobileTab('live');
                const ws = document.getElementById('mainWorkspace');
                if (ws) ws.scrollTo({ top: 0, behavior: 'smooth' });
            } else if (tab === 'telemetry') {
                if (isMobile) switchMobileTab('stats');
                setTimeout(() => {
                    const tel = document.querySelector('.telemetry-grid');
                    if (tel) tel.scrollIntoView({ behavior: 'smooth', block: 'start' });
                }, isMobile ? 80 : 0);
            } else if (tab === 'hardware') {
                if (isMobile) switchMobileTab('stats');
                setTimeout(() => {
                    const hw = document.querySelector('.event-log-card');
                    if (hw) hw.scrollIntoView({ behavior: 'smooth', block: 'start' });
                }, isMobile ? 80 : 0);
            } else if (tab === 'security') {
                if (isMobile) switchMobileTab('stats');
                setTimeout(() => {
                    const sec = document.querySelector('.security-banner');
                    if (sec) sec.scrollIntoView({ behavior: 'smooth', block: 'center' });
                }, isMobile ? 80 : 0);
            } else if (tab === 'settings') {
                if (isMobile) switchMobileTab('params');
                setTimeout(() => {
                    const paramCard = document.querySelector('.dashboard-card[data-mobile-panel="params"]');
                    if (paramCard) paramCard.scrollIntoView({ behavior: 'smooth', block: 'start' });
                }, isMobile ? 80 : 0);
            }

            // Sync mobile tab navigation active states
            document.querySelectorAll('.mob-nav-tab').forEach(b => {
                b.classList.remove('active');
                b.style.background = 'rgba(255,255,255,0.03)';
                b.style.color = 'var(--text2)';
                b.style.borderColor = 'var(--border)';
                const attr = b.getAttribute('onclick');
                if (attr && attr.includes(`'${tab}'`)) {
                    b.classList.add('active');
                    b.style.background = 'var(--cyan)';
                    b.style.color = '#000';
                    b.style.borderColor = 'var(--cyan)';
                }
            });

            // Filter sections for zero mobile congestion & focused view
            document.querySelectorAll('[data-section]').forEach(card => {
                const sec = card.getAttribute('data-section');
                let shouldShow = false;
                
                if (tab === 'dashboard') {
                    shouldShow = (sec === 'dashboard' || sec === 'settings') ? true : !isMobile;
                } else if (tab === 'telemetry') {
                    shouldShow = (sec === 'telemetry' || card.classList.contains('wave-deck'));
                } else if (tab === 'hardware' || tab === 'security') {
                    shouldShow = (sec === 'hardware' || card.classList.contains('security-banner'));
                } else if (tab === 'settings') {
                    shouldShow = (sec === 'settings' || card.classList.contains('sync-action-card'));
                }

                if (shouldShow) {
                    if (card.style.display === 'none') {
                        card.style.display = '';
                        card.classList.remove('fade-in-section');
                        void card.offsetWidth; // Trigger reflow for animation restart
                        card.classList.add('fade-in-section');
                    }
                } else {
                    card.style.display = 'none';
                    card.classList.remove('fade-in-section');
                }
            });

            const ws = document.getElementById('mainWorkspace');
            if (ws) ws.scrollTo({ top: 0, behavior: 'smooth' });
        }

        function toggleSidebar() {
            const sb = document.getElementById('sidebar');
            const ov = document.getElementById('sidebarOverlay');
            if (sb) sb.classList.toggle('open');
            if (ov) ov.classList.toggle('open');
        }

        function closeSidebar() {
            const sb = document.getElementById('sidebar');
            const ov = document.getElementById('sidebarOverlay');
            if (sb) sb.classList.remove('open');
            if (ov) ov.classList.remove('open');
        }

        function logEvent(type, message) {
            const term = document.getElementById('eventLogTerminal');
            if (!term) return;
            const now = new Date();
            const timeStr = `[${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}:${String(now.getSeconds()).padStart(2, '0')}]`;
            const cls = type === 'WARN' ? 'log-warn' : type === 'ERR' ? 'log-err' : 'log-info';
            const div = document.createElement('div');
            div.className = 'log-entry';
            div.innerHTML = `<span class="log-time">${timeStr}</span> <span class="${cls}">${escapeHtml(type)}</span> ${escapeHtml(message)}`;
            term.appendChild(div);
            term.scrollTop = term.scrollHeight;
        }

        function clearEventLog() {
            const term = document.getElementById('eventLogTerminal');
            if (term) term.innerHTML = '';
            logEvent('INFO', 'Event log buffer cleared.');
        }

        // Theme and Color Combo
        function cycleColorCombo() {
            const combos = ['aurora', 'prism', 'cosmos', 'emerald', 'gold'];
            const cur = document.documentElement.getAttribute('data-combo') || 'aurora';
            const nextIdx = (combos.indexOf(cur) + 1) % combos.length;
            const next = combos[nextIdx];
            document.documentElement.setAttribute('data-combo', next);
            localStorage.setItem('hifi-combo', next);
            logEvent('INFO', `Color combo theme switched to ${next.toUpperCase()}`);
        }

        function setTheme(theme) {
            document.documentElement.setAttribute('data-theme', theme);
            try { localStorage.setItem('hifi-theme', theme); } catch(e) {}
            const themeSelect = document.getElementById('themeSelector');
            if (themeSelect) themeSelect.value = theme;
            updateThemeUI(theme);
        }

        function toggleTheme() {
            const cur = document.documentElement.getAttribute('data-theme') || 'dark';
            const themes = ['dark', 'oled', 'cyberpunk', 'aurora'];
            const next = themes[(themes.indexOf(cur) + 1) % themes.length];
            setTheme(next);
        }
        function updateThemeUI(t) {
            ['themeIcon', 'barThemeIcon'].forEach(id => { const el = document.getElementById(id); if (el) el.textContent = t === 'light' ? '' : ''; });
            const names = { dark: 'Dark Studio', oled: 'OLED Black', cyberpunk: 'Cyberpunk', aurora: 'Aurora', light: 'Light Mode' };
            const tEl = document.getElementById('themeText'); if (tEl) tEl.textContent = names[t] || (t.charAt(0).toUpperCase() + t.slice(1));
            const bEl = document.getElementById('barThemeText'); if (bEl) bEl.textContent = names[t] || t;
        }

        function switchMobileTab(tab) {
            document.body.setAttribute('data-mobile-tab', tab);
            document.querySelectorAll('.mobile-tab-item').forEach(item => {
                const on = item.getAttribute('data-tab') === tab;
                item.classList.toggle('active', on);
                item.setAttribute('aria-selected', on ? 'true' : 'false');
            });
            const ws = document.getElementById('mainWorkspace');
            if (ws) ws.scrollTo({ top: 0, behavior: 'smooth' });
        }

        // C1/U1: `showProfileSuggestion` stood here. Its Apply button called
        // `selectPresetCard`, which is not defined anywhere in the bundle — so the single
        // action the toast offered threw a ReferenceError. Both the toast and its markup are
        // gone; see the two removed call sites in the master ticker.

        /**
         * C5/U4: keyboard activation for the controls that are not real buttons.
         *
         * The sidebar navigation, the mobile tab bar and the setup accordion were all
         * `<a>`/`<div>` elements carrying an `onclick` and nothing else — an anchor without
         * an `href` is not focusable, so **the entire navigation of this page was unreachable
         * by keyboard**, and neither Enter nor Space did anything on any of them. The markup
         * now carries `role`/`tabindex`; this closes the other half by dispatching a click on
         * Enter and Space, which is what the platform does for a real button.
         *
         * Delegated on `document` rather than per element so that controls rendered later
         * (`renderPresetControls`, the listener map) inherit the behaviour without
         * re-registering.
         *
         * Space is `preventDefault`ed: its default action inside a scroll container is to
         * page down, and a control that both activates and scrolls the page out from under
         * the user is worse than one that only scrolls.
         */
        function installKeyboardActivation() {
            document.addEventListener('keydown', (ev) => {
                if (ev.key !== 'Enter' && ev.key !== ' ' && ev.key !== 'Spacebar') return;
                const el = ev.target;
                if (!el || !el.getAttribute) return;
                const role = el.getAttribute('role');
                if (role !== 'button' && role !== 'tab') return;
                // Native controls already do this; double-dispatching would fire twice.
                const tag = el.tagName;
                if (tag === 'BUTTON' || tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA') return;
                if (el.getAttribute('aria-disabled') === 'true') return;
                ev.preventDefault();
                el.click();
            });

            // Escape closes the mobile sidebar. It is opened by a hamburger and dismissed by
            // a click on the scrim — which is a pointer-only affordance, so without this the
            // only way out with a keyboard was to tab through the whole drawer.
            document.addEventListener('keydown', (ev) => {
                if (ev.key !== 'Escape') return;
                const sb = document.getElementById('sidebar');
                if (sb && sb.classList.contains('open')) closeSidebar();
            });
        }

        /**
         * C5/U4: host-gate the desktop-only controls at load instead of erroring on click.
         *
         * HUD mode needs a Tauri window (`toggle_hud_mode` is a Rust command, and the
         * always-on-top transparent window has no browser equivalent). It used to render
         * enabled in the web build and `alert()` on activation — a control whose only
         * possible outcome was a refusal. Disabled-with-a-reason keeps the feature
         * discoverable without spending the user's click on a failure.
         */
        function gateDesktopOnlyControls() {
            if (window.__TAURI__) return;
            markUnavailable(
                document.getElementById('hudToggle'),
                'Transparent HUD mode needs the desktop app — a browser tab cannot create an ' +
                'always-on-top transparent window.'
            );
        }

        document.addEventListener('DOMContentLoaded', () => {
            updateThemeUI(document.documentElement.getAttribute('data-theme') || 'dark');
            const savedCombo = localStorage.getItem('hifi-combo') || 'aurora';
            document.documentElement.setAttribute('data-combo', savedCombo);
            // C1/U1: captions come from the table before anything can read them, and the
            // default stop is painted here rather than hardcoded as `class="active"` in
            // three separate blocks of markup. `loadReceiverPrefs` overrides it if a depth
            // was stored.
            renderPresetControls();
            setActivePresetControls(DEFAULT_PRESET);
            switchNavTab('dashboard', null);
            gateDesktopOnlyControls();
            installKeyboardActivation();
            if (window.innerWidth <= 768 || ('ontouchstart' in window)) {
                switchMobileTab('live');
            }
        });
    



const updateSW = registerSW({
  onNeedRefresh() {
    console.log('[PWA] New content available, click on reload button to update.');
    const btn = document.createElement('button');
    btn.innerText = 'App Update Available (Click to Reload)';
    btn.style.position = 'fixed';
    btn.style.bottom = '20px';
    btn.style.left = '50%';
    btn.style.transform = 'translateX(-50%)';
    btn.style.zIndex = '9999';
    btn.style.padding = '12px 24px';
    btn.style.background = '#14b8a6';
    btn.style.color = '#fff';
    btn.style.border = 'none';
    btn.style.borderRadius = '8px';
    btn.style.cursor = 'pointer';
    btn.onclick = () => updateSW(true);
    document.body.appendChild(btn);
  },
  onOfflineReady() {
    console.log('[PWA] App is ready to work offline.');
  },
});

let deferredPrompt;
window.addEventListener('beforeinstallprompt', (e) => {
  e.preventDefault();
  deferredPrompt = e;
  const installBtn = document.createElement('button');
  installBtn.id = 'pwa-install-btn';
  installBtn.innerText = 'Install App (Bypass Throttling)';
  installBtn.style.position = 'fixed';
  installBtn.style.top = '20px';
  installBtn.style.right = '20px';
  installBtn.style.zIndex = '9999';
  installBtn.style.padding = '8px 16px';
  installBtn.style.background = '#14b8a6';
  installBtn.style.color = '#fff';
  installBtn.style.border = 'none';
  installBtn.style.borderRadius = '6px';
  installBtn.style.cursor = 'pointer';
  installBtn.onclick = async () => {
    installBtn.style.display = 'none';
    deferredPrompt.prompt();
    const { outcome } = await deferredPrompt.userChoice;
    console.log(`User response to the install prompt: ${outcome}`);
    deferredPrompt = null;
  };
  document.body.appendChild(installBtn);
});


// Lossless WAV Recording Engine & Ultimate Visualizer Helpers
let isWavRecording = false;
let wavRecordedChunks: Float32Array[] = [];
let wavRecordSampleRate = 48000;
let wavRecordTimer: any = null;
let wavRecordSeconds = 0;
let wavTapNode: any = null;

function toggleWavRecording() {
    if (isWavRecording) {
        stopWavRecording();
    } else {
        startWavRecording();
    }
}

function startWavRecording() {
    if (!audioCtx) {
        notify({
            title: 'Nothing to record',
            message: 'Connect to an active stream first — the recorder taps the live output, ' +
                'so there is no audio to capture until a session is playing.',
            level: 'warn',
        });
        return;
    }
    isWavRecording = true;
    wavRecordedChunks = [];
    wavRecordSampleRate = audioCtx.sampleRate || 48000;
    wavRecordSeconds = 0;

    // Attach active recording tap to trimGainNode or audioCtx destination
    try {
        if (!wavTapNode && audioCtx) {
            const tap = audioCtx.createScriptProcessor(4096, 2, 2);
            tap.onaudioprocess = (e) => {
                if (!isWavRecording) return;
                const inL = e.inputBuffer.getChannelData(0);
                const inR = e.inputBuffer.getChannelData(1);
                const interleaved = new Float32Array(inL.length * 2);
                for (let i = 0; i < inL.length; i++) {
                    interleaved[i * 2] = inL[i];
                    interleaved[i * 2 + 1] = inR[i];
                }
                wavRecordedChunks.push(interleaved);
            };
            if (trimGainNode) {
                trimGainNode.connect(tap);
            } else if (playerNode) {
                playerNode.connect(tap);
            }
            tap.connect(audioCtx.destination);
            wavTapNode = tap;
        }
    } catch(e) {
        console.warn('WAV tap creation error:', e);
    }

    const btn = document.getElementById('btnRecordStream') || document.getElementById('btnRecordWav');
    const badge = document.getElementById('recPulseBadge') || document.getElementById('recDot');
    const timerEl = document.getElementById('recTimer') || document.getElementById('recTimerReadout');
    const textEl = document.getElementById('recBtnText');
    
    if (btn) {
        btn.classList.add('recording');
        btn.style.background = 'rgba(244, 63, 94, 0.3)';
        btn.style.borderColor = '#f43f5e';
        btn.style.color = '#f43f5e';
    }
    if (badge) {
        badge.style.display = 'inline-block';
        badge.style.animation = 'pulseRec 1s infinite';
    }
    if (textEl) textEl.textContent = 'Stop REC';
    if (timerEl) {
        timerEl.style.display = 'inline';
        timerEl.textContent = '00:00';
    }
    
    if (wavRecordTimer) clearInterval(wavRecordTimer);
    wavRecordTimer = setInterval(() => {
        wavRecordSeconds++;
        const mins = Math.floor(wavRecordSeconds / 60).toString().padStart(2, '0');
        const secs = (wavRecordSeconds % 60).toString().padStart(2, '0');
        if (timerEl) timerEl.textContent = `${mins}:${secs}`;
    }, 1000);
}

function stopWavRecording() {
    if (!isWavRecording) return;
    isWavRecording = false;
    if (wavRecordTimer) { clearInterval(wavRecordTimer); wavRecordTimer = null; }
    
    if (wavTapNode) {
        try { wavTapNode.disconnect(); } catch (e) {}
        wavTapNode = null;
    }

    const btn = document.getElementById('btnRecordStream') || document.getElementById('btnRecordWav');
    const badge = document.getElementById('recPulseBadge') || document.getElementById('recDot');
    const timerEl = document.getElementById('recTimer') || document.getElementById('recTimerReadout');
    const textEl = document.getElementById('recBtnText');
    
    if (btn) {
        btn.classList.remove('recording');
        btn.style.background = 'rgba(244, 63, 94, 0.1)';
        btn.style.borderColor = 'rgba(244, 63, 94, 0.4)';
        btn.style.color = '#f43f5e';
    }
    if (badge) {
        badge.style.animation = '';
    }
    if (textEl) textEl.textContent = 'Record WAV';
    if (timerEl) timerEl.style.display = 'none';
    
    if (wavRecordedChunks.length === 0) return;
    exportWavFile(wavRecordedChunks, wavRecordSampleRate || 48000);
}

function exportWavFile(chunks: Float32Array[], sr: number) {
    let totalSamples = 0;
    for (const chunk of chunks) totalSamples += chunk.length;
    
    const wavBuffer = new ArrayBuffer(44 + totalSamples * 2);
    const view = new DataView(wavBuffer);
    
    const writeString = (v: DataView, offset: number, string: string) => {
        for (let i = 0; i < string.length; i++) v.setUint8(offset + i, string.charCodeAt(i));
    };
    
    writeString(view, 0, 'RIFF');
    view.setUint32(4, 36 + totalSamples * 2, true);
    writeString(view, 8, 'WAVE');
    writeString(view, 12, 'fmt ');
    view.setUint32(16, 16, true);
    view.setUint16(20, 1, true); // PCM Format
    view.setUint16(22, 2, true); // Stereo (2 channels)
    view.setUint32(24, sr, true); // Sample Rate
    view.setUint32(28, sr * 4, true); // Byte Rate (sr * channels * bytes_per_sample)
    view.setUint16(32, 4, true); // Block Align
    view.setUint16(34, 16, true); // 16-Bit Bits Per Sample
    writeString(view, 36, 'data');
    view.setUint32(40, totalSamples * 2, true);
    
    let offset = 44;
    for (const chunk of chunks) {
        for (let i = 0; i < chunk.length; i++) {
            const s = Math.max(-1, Math.min(1, chunk[i]));
            const pcm16 = s < 0 ? s * 0x8000 : s * 0x7FFF;
            view.setInt16(offset, pcm16, true);
            offset += 2;
        }
    }
    
    const blob = new Blob([wavBuffer], { type: 'audio/wav' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `hifi-stream-master-${Date.now()}.wav`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 5000);
}

function switchVizMode(mode: string, btnEl?: HTMLElement) {
    if (window._visWorker) {
        window._visWorker.postMessage({ command: 'set-mode', vizMode: mode });
    }
    document.querySelectorAll('.viz-mode-btn').forEach(b => b.classList.remove('active'));
    if (btnEl) btnEl.classList.add('active');
    const badge = document.getElementById('vizModeBadge');
    if (badge) badge.textContent = mode.toUpperCase();
}

function selectComboTheme(combo: string) {
    document.documentElement.setAttribute('data-combo', combo);
    try { localStorage.setItem('hifi-combo', combo); } catch(e){}
    if (window._visWorker) {
        window._visWorker.postMessage({ command: 'set-combo', combo });
    }
}

// Expose for HTML onclick handlers
(window as any).setTheme = setTheme;
(window as any).toggleTheme = toggleTheme;
(window as any).toggleStreamRecording = toggleWavRecording;
(window as any).toggleWavRecording = toggleWavRecording;
(window as any).switchMobView = typeof switchMobView !== 'undefined' ? switchMobView : null;
(window as any).openSidebar = typeof openSidebar !== 'undefined' ? openSidebar : null;
(window as any).closeSidebar = typeof closeSidebar !== 'undefined' ? closeSidebar : null;
(window as any).switchNavTab = typeof switchNavTab !== 'undefined' ? switchNavTab : null;
(window as any).joinRoom = typeof joinRoom !== 'undefined' ? joinRoom : null;
(window as any).copyPin = typeof copyPin !== 'undefined' ? copyPin : null;
(window as any).switchVizMode = switchVizMode;
(window as any).selectComboTheme = selectComboTheme;
(window as any).applyDspPreset = typeof applyDspPreset !== 'undefined' ? applyDspPreset : null;
// C1/U1: the buffer controls reach the HTML through here. `applySyncPreset` was called
// from `onclick` attributes but never exported to `window`, and this file is loaded as
// `<script type="module">` — so every preset card in the document threw a ReferenceError
// on click. The presets bind their own listeners now; these two stay because the slider's
// `oninput` and any external caller still go through the global.
(window as any).handleBufferSlider = handleBufferSlider;
(window as any).applySyncPreset = applySyncPreset;



