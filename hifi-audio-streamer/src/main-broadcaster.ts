// @ts-nocheck
import extractorUrl from './audio/PCMExtractorWorklet.ts?worker&url';
import VisualizerWorker from './workers/visualizer.worker?worker';
import { io } from 'socket.io-client';
import dspInit, { EcdhKeypair, encrypt_master_key } from './dsp/dsp-kernel.js';
import { invoke } from '@tauri-apps/api/core';
// C1/U1: the per-viewer buffering override was a sixth hardcoded preset→ms mapping
// ("Force Esports (3.5ms)" and four siblings), disagreeing with all five on the receiver
// side. The options are generated from the one table now, and carry no ms figure — the
// receiver resolves the id it is sent through the same table.
import { PRESETS } from './presets.js';
// C5/U4: `confirm()` for the two kick paths and `alert()` for the two capture failures are
// replaced by DOM equivalents that do not stop the event loop the capture graph runs on.
import { notify, notifyError, confirmDialog } from './ui/notify.js';
        /**
         * Detect Wasm SIMD support once and pick the matching DSP kernel bundle.
         * Both bundles share the same JS glue — only the internal DSP hot loops differ
         * (dsp-kernel.simd.wasm uses f32x4). Falls back to the universal scalar bundle
         * when the engine rejects the f32x4 validation probe.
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
                simd = WebAssembly.validate(new Uint8Array([
                    0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3,
                    2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11
                ]));
            } catch (e) { simd = false; }
            try {
                // Relaxed-SIMD probe: f32x4.relaxed_madd. Safe fallback chain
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
         * Escapes HTML entities to prevent Cross-Site Scripting (XSS) when interpolating network names, IPs, or URL parameters into innerHTML.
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
        let isStreaming = false; // P8: declared first   socket.on('connect') references it immediately
        let sessionMasterKey = null;
        let sessionMasterKeyHex = null;
        let dspKernelInited = false;
        var _allNetworkUrls = window._allNetworkUrls || []; // Hoisted global array to prevent Temporal Dead Zone when fetchNetworkInfo() is called early
        // Note on PIN security: PINs passed via ?pin= in query strings or to /api/qr are convenient for local home Wi-Fi pairing.
        // For untrusted LANs or public internet deployments, use TLS (HTTPS/WSS) and consider requiring manual PIN entry to avoid URL leakage in browser history or reverse proxy logs.
        let activeRoomPin = null;
        let broadcasterToken = null;
        let activeNativeSession: { active: boolean; pin: string; format: string; transport: string } | null = null;
        let nativePollInterval: number | null = null;
        let lastLiveSampleRateHz = 48000;
        let lastApiListenerCount = 0;
        let smoothedLinkNonStreamingCount = 0;
        let networkInfoRetryCount = 0;
        let networkRetryTimer: number | null = null;
        const listenerPqsEma = new Map<string, number>();

        const nativeMeterState = {
            rmsL: 0,
            rmsR: 0,
            peakL: 0,
            peakR: 0,
            waveL: new Float32Array(64),
            waveR: new Float32Array(64),
            updatedAt: 0,
        };
        let nativeLiveTelemetry: {
            sampleRateHz: number;
            format: string;
            formatLabel: string;
            bitrateKbps: number;
            chunkMs: number;
            activeReceivers: number;
        } | null = null;

        function nominalBitrateKbps(format: string, srHz: number): number {
            const f = (format || 'auto').toLowerCase();
            if (f.includes('lowlatency')) return 256;
            if (f.includes('opus')) return 320;
            if (f.includes('float64')) return Math.round((srHz * 2 * 64) / 1000);
            if (f.includes('float32') || f.includes('int32')) return Math.round((srHz * 2 * 32) / 1000);
            if (f === 'auto' || f.includes('int24')) return Math.round((srHz * 2 * 24) / 1000);
            return Math.round((srHz * 2 * 16) / 1000);
        }

        function syncPresetAndPipelineUi(formatKey: string, isNative: boolean, customLabel?: string) {
            const fmt = (formatKey || 'auto').toLowerCase();
            const fmtSel = document.getElementById('audioFormat') as HTMLSelectElement | null;
            if (fmtSel) {
                const hasOpt = Array.from(fmtSel.options).some(o => o.value === fmt);
                if (hasOpt) fmtSel.value = fmt;
            }
            const cards = document.querySelectorAll('.sb-preset-card');
            let matched: Element | null = null;
            cards.forEach(c => {
                if (c.getAttribute('onclick')?.includes(`'${fmt}'`)) matched = c;
            });
            if (matched) {
                cards.forEach(c => {
                    const active = c === matched;
                    c.classList.toggle('active', active);
                    c.setAttribute('aria-checked', active ? 'true' : 'false');
                });
            }
            const titleEl = document.getElementById('activePipelineTitle');
            const descEl = document.getElementById('activePipelineDesc');
            if (titleEl && descEl) {
                if (isNative) {
                    if (fmt === 'auto' || fmt === 'int24') {
                        titleEl.textContent = customLabel ? `WASAPI Direct · ${customLabel}` : 'Hardware WASAPI Direct Pipeline';
                        descEl.textContent = 'Direct 24-bit loopback capture for 1–4 clean receivers, stepping dynamically to Fullband Opus packet aggregation for larger wireless groups.';
                    } else if (fmt.includes('opus')) {
                        titleEl.textContent = customLabel ? `WASAPI Opus · ${customLabel}` : 'Hardware WASAPI Opus Pipeline';
                        descEl.textContent = 'Adaptive 48 kHz Fullband Opus stream scaling packet cadence dynamically to keep multi-device wireless timing lock tight.';
                    } else {
                        titleEl.textContent = customLabel ? `WASAPI Direct · ${customLabel}` : 'Hardware WASAPI Bit-Perfect Pipeline';
                        descEl.textContent = 'Direct loopback hardware capture bypassing OS mixing and resamplers for zero-latency wired/wireless delivery.';
                    }
                } else {
                    titleEl.textContent = 'Web Audio 32-Bit Float Pipeline';
                    descEl.textContent = 'Web Audio processes in 32-bit float end-to-end with echo cancellation, noise suppression, and AGC bypassed.';
                }
            }
        }

        const isTauriEnv = window.location.origin.includes('tauri.localhost') || window.location.protocol === 'tauri:' || !!(window as any).__TAURI_INTERNALS__;
        const serverBaseUrl = isTauriEnv ? 'http://127.0.0.1:3000' : '';

        // Force WebSocket transport only (`transports: ['websocket']`) on cold connection to eliminate HTTP long-polling upgrade jitter under load.
        const socket = io(serverBaseUrl || undefined, { transports: ['websocket'], reconnectionDelayMax: 5000, auth: { version: '7.0.0' } });
        
        import('./wasm-broadcaster/wasm-broadcaster.js').then(mod => {
            mod.default().then(() => {
                console.log("\uD83D\uDE80 Rust WASM Broadcaster Engine Initialized");
            }).catch(err => {
                console.warn("WASM Broadcaster init failed (non-critical):", err);
            });
        }).catch(() => {/* WASM not available */});

        // Auto-recover registration if socket reconnects while streaming
        socket.on('connect', () => {
            if (isStreaming) socket.emit('join-broadcaster', { pin: activeRoomPin || document.getElementById('customPinInput')?.value?.trim() || undefined, token: broadcasterToken });
        });

        socket.on('broadcaster-registered', (data) => {
            if (data && data.pin) {
                activeRoomPin = data.pin;
                if (data.token) broadcasterToken = data.token;
                const pinWrap = document.getElementById('pinBadgeWrap');
                const pinTxt = document.getElementById('activePinText');
                if (pinWrap && pinTxt) {
                    pinTxt.textContent = data.pin;
                    pinWrap.style.display = 'flex';
                }
                fetchNetworkInfo();
                setupGlobalWebTransport();
            }
        });

        socket.on('room-expired', (data) => {
            if (isStreaming) {
                console.warn(`Room PIN ${data ? data.pin || '' : ''} expired after 10 minutes of inactivity. Re-registering room...`);
                socket.emit('join-broadcaster', { pin: activeRoomPin || document.getElementById('customPinInput')?.value?.trim() || undefined, token: broadcasterToken });
            }
        });

        window.updateMasterVolume = function(val) {
            const vol = parseInt(val, 10) / 100.0;
            const lbl = document.getElementById('volumeValueLabel');
            if (lbl) lbl.textContent = val + '%';
            if (socket && isStreaming) {
                socket.emit('set-volume', { target: 'all', volume: vol, token: broadcasterToken });
            }
        };

        function copyPin(el) {
            if (!activeRoomPin) return;
            navigator.clipboard.writeText(activeRoomPin).catch(() => { });
            const orig = el.innerHTML;
            el.innerHTML = '<span> Copied PIN!</span>';
            setTimeout(() => el.innerHTML = orig, 2000);
        }

        let audioCtx = null;
        let mediaStream = null;
        let extractorNode = null;
        let sharedInterval = null;
        const qosProfileState = {
            autoQosActive: true,
            currentMode: 'float32',
            lastAdjustmentTime: 0,
            consecutiveCleanTicks: 0,
            consecutiveBadTicks: 0
        };
        let isHitlessRedundancyActive = true;
        let silentSink = null;
        let splitterNode = null;
        let analyserLeft = null;
        let analyserRight = null;

        const peerConnections = new Map();
        const dataChannels = new Map();
        let globalWebTransportWriter = null;
        let globalWebTransportSession = null;

        let totalBytesSent = 0;
        let lastBytesSent = 0;
        let statsInterval = null;

        let canvas = document.getElementById('visualizerCanvas');
        let canvasCtx = null;
        let animFrameId = null;

        const sourceTypeSelect = document.getElementById('sourceType');
        const audioDeviceGroup = document.getElementById('audioDeviceGroup');
        const audioDeviceSelect = document.getElementById('audioDeviceSelect');

        function saveBroadcasterPrefs() {
            try {
                localStorage.setItem('hifi_tx_format', document.getElementById('audioFormat')?.value || 'float32');
                localStorage.setItem('hifi_tx_transport', document.getElementById('transportType')?.value || 'udp');
                localStorage.setItem('hifi_tx_profile', document.getElementById('sampleRateMode')?.value || 'native');
                localStorage.setItem('hifi_tx_pin', document.getElementById('customPinInput')?.value || '');
            } catch (e) { }
        }
        function loadBroadcasterPrefs() {
            if (activeNativeSession?.active) return;
            try {
                const pin = localStorage.getItem('hifi_tx_pin');
                if (pin && document.getElementById('customPinInput')) (document.getElementById('customPinInput') as HTMLInputElement).value = pin;
                const fmt = localStorage.getItem('hifi_tx_format') || 'auto';
                const trans = localStorage.getItem('hifi_tx_transport');
                if (trans && document.getElementById('transportType')) (document.getElementById('transportType') as HTMLSelectElement).value = trans;
                const prof = localStorage.getItem('hifi_tx_profile');
                if (prof && document.getElementById('sampleRateMode')) {
                    (document.getElementById('sampleRateMode') as HTMLSelectElement).value = prof;
                }
                const bypass = document.getElementById('nativeDesktopBypass') as HTMLInputElement | null;
                syncPresetAndPipelineUi(fmt, !!bypass?.checked);
            } catch (e) { }
        }
        
        function updateBypassHelperText(isChecked) {
            const el = document.getElementById('bypassHelperText');
            if (!el) return;
            if (isChecked) {
                el.innerHTML = '<strong>Active:</strong> Direct UDP Multicast to Desktop &amp; Native Android Receiver. <em>(Uncheck to stream to mobile web browsers).</em>';
                if (el.parentElement) {
                    el.parentElement.style.background = 'rgba(245, 158, 11, 0.08)';
                    el.parentElement.style.borderColor = 'rgba(245, 158, 11, 0.25)';
                }
            } else {
                el.innerHTML = '<strong>Active:</strong> Universal Web Mode (WebTransport / WebSockets) streaming losslessly to all mobile &amp; browser listeners.';
                if (el.parentElement) {
                    el.parentElement.style.background = 'rgba(6, 182, 212, 0.08)';
                    el.parentElement.style.borderColor = 'rgba(6, 182, 212, 0.25)';
                }
            }
        }
        window.updateBypassHelperText = updateBypassHelperText;

        window.addEventListener('load', () => {
            setTimeout(loadBroadcasterPrefs, 250);
            const pinEl = document.getElementById('customPinInput');
            if (pinEl) pinEl.addEventListener('input', saveBroadcasterPrefs);
            installKeyboardActivation();
        });

        /**
         * C5/U4: Enter/Space activation for the `div`-based controls on this page.
         *
         * The three format preset cards carry an `onclick` and were otherwise inert markup —
         * not focusable, not announced, and impossible to select without a pointer. The
         * markup now carries `role="radio"`/`tabindex`; this supplies the activation half.
         * Delegated on `document` so dynamically rendered controls (the listener map's
         * per-device rows) get it for free.
         */
        function installKeyboardActivation() {
            document.addEventListener('keydown', (ev) => {
                if (ev.key !== 'Enter' && ev.key !== ' ' && ev.key !== 'Spacebar') return;
                const el = ev.target;
                if (!el || !el.getAttribute) return;
                const role = el.getAttribute('role');
                if (role !== 'button' && role !== 'radio' && role !== 'tab') return;
                const tag = el.tagName;
                if (tag === 'BUTTON' || tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA') return;
                if (el.getAttribute('aria-disabled') === 'true') return;
                ev.preventDefault();
                el.click();
            });
        }

        async function applyNativeFormatChange(newFormat: string) {
            if (!activeNativeSession?.active || typeof invoke !== 'function') return;
            const pin = activeNativeSession.pin || (document.getElementById('customPinInput') as HTMLInputElement)?.value || '52460288';
            const transport = activeNativeSession.transport || (document.getElementById('transportType') as HTMLSelectElement)?.value || 'udp';
            const sourceType = (document.getElementById('sourceType') as HTMLSelectElement)?.value || 'system';
            try {
                await invoke('stop_native_audio');
                await new Promise(r => setTimeout(r, 150));
                await invoke('start_native_audio', {
                    pin,
                    format: newFormat,
                    transport,
                    keyHex: null,
                    sourceType,
                    sourcePid: null,
                });
                applyNativeAudioUiState({ active: true, pin, format: newFormat, transport });
            } catch (e) {
                console.warn('Failed to re-apply native format:', e);
            }
        }

        function applyPreset(format, rateMode, cardEl) {
            document.getElementById('audioFormat').value = format;
            document.getElementById('sampleRateMode').value = rateMode;
            document.querySelectorAll('.sb-preset-card').forEach(c => c.classList.remove('active'));
            cardEl.classList.add('active');
            // C5/U4: the cards are a radio group; mirror the selection for assistive tech,
            // which previously had only the `active` class to go on and could not read it.
            document.querySelectorAll('.sb-preset-card').forEach(c => {
                c.setAttribute('aria-checked', c.classList.contains('active') ? 'true' : 'false');
            });
            const workletMode = format === 'auto' ? 'int24' : format;
            if (extractorNode && audioCtx) {
                extractorNode.port.postMessage({ mode: workletMode, sampleRate: audioCtx.sampleRate });
            }
            if (activeNativeSession?.active) {
                applyNativeFormatChange(format);
            }
            syncPresetAndPipelineUi(format, !!(document.getElementById('nativeDesktopBypass') as HTMLInputElement | null)?.checked);
            saveBroadcasterPrefs();
            createRipple(cardEl);
        }

        document.getElementById('audioFormat')?.addEventListener('change', (e) => {
            const val = (e.target as HTMLSelectElement)?.value || 'auto';
            const workletMode = val === 'auto' ? 'int24' : val;
            if (extractorNode && audioCtx) extractorNode.port.postMessage({ mode: workletMode, sampleRate: audioCtx.sampleRate });
            if (activeNativeSession?.active && val) {
                applyNativeFormatChange(val);
            }
            syncPresetAndPipelineUi(val, !!(document.getElementById('nativeDesktopBypass') as HTMLInputElement | null)?.checked);
            saveBroadcasterPrefs();
        });
        document.getElementById('transportType')?.addEventListener('change', (e) => {
            saveBroadcasterPrefs();
        });
        document.getElementById('sampleRateMode')?.addEventListener('change', (e) => {
            const rawFmt = (document.getElementById('audioFormat') as HTMLSelectElement)?.value || 'auto';
            const workletMode = rawFmt === 'auto' ? 'int24' : rawFmt;
            if (extractorNode && audioCtx) extractorNode.port.postMessage({ mode: workletMode, sampleRate: audioCtx.sampleRate });
            saveBroadcasterPrefs();
        });

        function createRipple(el) {
            const r = document.createElement('span');
            r.style.cssText = 'position:absolute;background:rgba(255,255,255,0.2);width:20px;height:20px;border-radius:50%;transform:scale(0);animation:rippleAnim 0.6s linear;';
            el.appendChild(r);
            setTimeout(() => r.remove(), 600);
        }

        async function populateAudioDevices() {
            try {
                const devices = await navigator.mediaDevices.enumerateDevices();
                const audioInputs = devices.filter(d => d.kind === 'audioinput');
                audioDeviceSelect.innerHTML = '<option value="default">System Default Input</option>';
                audioInputs.forEach((device, index) => {
                    const label = device.label || `Audio Input Device ${index + 1}`;
                    const option = document.createElement('option');
                    option.value = device.deviceId;
                    option.textContent = ` ${label}`;
                    audioDeviceSelect.appendChild(option);
                });
            } catch (err) { console.warn('Could not enumerate audio devices:', err); }
        }

        sourceTypeSelect.addEventListener('change', async () => {
            if (sourceTypeSelect.value === 'mic') {
                audioDeviceGroup.style.display = 'block';
                await populateAudioDevices();
            } else {
                audioDeviceGroup.style.display = 'none';
            }
        });
        populateAudioDevices();

        const pendingIceCandidates = new Map();
        let rtcConfig = {
            iceServers: [{ urls: 'stun:stun.l.google.com:19302' }, { urls: 'stun:stun1.l.google.com:19302' }],
            bundlePolicy: 'max-bundle', rtcpMuxPolicy: 'require'
        };
        fetch(`${serverBaseUrl}/api/ice-servers`).then(r => r.json()).then(data => {
            if (data && data.iceServers) rtcConfig.iceServers = data.iceServers;
        }).catch(e => console.warn('[WebRTC] Could not fetch dynamic ICE servers:', e));
        const listenerRegistry = new Map();
        let listenerInterval = null;

        function renderListenerMap() {
            const map = document.getElementById('listenerMap');
            const badge = document.getElementById('listenerCountBadge');
            const dBtn = document.getElementById('disconnectAllBtn');
            if (!map) return;
            const count = Math.max(listenerRegistry.size, lastApiListenerCount);
            badge.textContent = String(count);
            badge.style.background = count > 0 ? 'rgba(34,197,94,0.15)' : 'rgba(100,116,139,0.1)';
            badge.style.color = count > 0 ? '#22c55e' : '#94a3b8';
            badge.style.borderColor = count > 0 ? 'rgba(34,197,94,0.3)' : 'rgba(100,116,139,0.2)';
            const hasWebPeers = Array.from(listenerRegistry.values()).some(v => v.sessionId !== 'native-udp');
            if (dBtn) dBtn.style.display = hasWebPeers ? 'inline-flex' : 'none';

            const bl = document.getElementById('barListeners');
            if (bl) bl.textContent = String(count);

            if (listenerRegistry.size === 0) {
                map.innerHTML = '<div id="listenerMapWaiting" class="listener-empty">Waiting for listeners... Open a network URL on your phone or tablet.</div>';
                return;
            }
            const waiting = document.getElementById('listenerMapWaiting');
            if (waiting) waiting.remove();

            const now = Date.now();
            Array.from(map.children).forEach(child => {
                const id = child.id?.replace('listener-', '');
                if (id && !listenerRegistry.has(id)) child.remove();
            });

            for (const [id, info] of listenerRegistry) {
                const isNativeUdp = info.sessionId === 'native-udp';
                const elapsed = Math.floor((now - info.joinedAt) / 1000);
                const mins = Math.floor(elapsed / 60);
                const secs = elapsed % 60;
                const dur = mins > 0 ? `${mins}m ${secs}s` : `${secs}s`;
                const ct = info.connType || { icon: 'NET', type: 'Network', label: 'NET', color: '#64748b' };
                const rawPqs: number | undefined = info.netStats?.pqs;
                let qosPqs: number | undefined = rawPqs;
                if (typeof rawPqs === 'number') {
                    const prev = listenerPqsEma.get(id);
                    qosPqs = typeof prev === 'number' ? prev * 0.7 + rawPqs * 0.3 : rawPqs;
                    listenerPqsEma.set(id, qosPqs);
                }
                let badgeText: string, badgeColor: string, badgeBg: string;
                if (isNativeUdp) {
                    const nj = info.netStats?.netJitterMs ?? 14;
                    if (nj <= 35) {
                        badgeText = 'UDP Direct';
                        badgeColor = '#10b981';
                        badgeBg = 'rgba(16,185,129,0.15)';
                    } else {
                        badgeText = `RF Jitter ${nj}ms`;
                        badgeColor = '#f59e0b';
                        badgeBg = 'rgba(245,158,11,0.15)';
                    }
                } else if (typeof qosPqs !== 'number') {
                    badgeText = 'Measuring';
                    badgeColor = '#94a3b8';
                    badgeBg = 'rgba(100,116,139,0.15)';
                } else if (qosPqs > 0.85) {
                    badgeText = `Locked (${Math.round(qosPqs * 100)}%)`;
                    badgeColor = '#10b981';
                    badgeBg = 'rgba(16,185,129,0.15)';
                } else if (qosPqs > 0.55) {
                    badgeText = `Degraded (${Math.round(qosPqs * 100)}%)`;
                    badgeColor = '#f59e0b';
                    badgeBg = 'rgba(245,158,11,0.15)';
                } else {
                    badgeText = `Poor (${Math.round(qosPqs * 100)}%)`;
                    badgeColor = '#ef4444';
                    badgeBg = 'rgba(239,68,68,0.15)';
                }

                const nativeStatLine = isNativeUdp
                    ? `Net Jitter: ${info.netStats?.netJitterMs ?? 14}ms | Group Delay: ${info.netStats?.groupDelayMs ?? 0}ms | Port ${info.port || 41234}`
                    : (info.sessionId === 'native-android' ? 'Native WebSocket Bypass' : (info.netStats ? `RTT: ${info.netStats.rtt || 0}ms | Jitter: ${info.netStats.jitter || 0}ms | Loss: ${Math.round((info.netStats.burstLossRate || 0) * 100)}%` : 'Waiting for network telemetry...'));

                let card = document.getElementById('listener-' + id);
                if (!card) {
                    card = document.createElement('div');
                    card.id = 'listener-' + id;
                    card.style.cssText = `background:rgba(13,17,32,0.85);border:1px solid ${ct.color}44;border-radius:12px;padding:0.9rem;display:flex;flex-direction:column;gap:0.55rem;position:relative;`;
                    const controlsHtml = isNativeUdp ? '' : `
                        <div style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.55rem;background:rgba(255,255,255,0.03);padding:0.5rem 0.65rem;border-radius:7px;border:1px solid rgba(255,255,255,0.05);">
                            <div style="display:flex;align-items:center;gap:0.35rem;width:100%;">
                                <span style="font-size:0.68rem;color:var(--text3);">Trim:</span>
                                <input type="range" min="-12" max="6" step="0.5" value="0" style="flex:1;height:4px;" oninput="sendDspOverride('${escapeHtml(id)}', parseFloat(this.value), document.getElementById('prof-override-${escapeHtml(id)}').value); this.nextElementSibling.textContent = (this.value >= 0 ? '+' : '') + this.value + 'dB';">
                                <span style="font-size:0.68rem;color:var(--teal);min-width:38px;text-align:right;">0dB</span>
                            </div>
                            <select id="prof-override-${escapeHtml(id)}" style="background:var(--surface);border:1px solid var(--border);color:var(--text);font-size:0.68rem;padding:0.25rem 0.4rem;border-radius:5px;width:100%;" onchange="sendDspOverride('${escapeHtml(id)}', parseFloat(this.previousElementSibling.querySelector('input').value), this.value)">
                                <option value="">Auto Profile</option>
                                ${PRESETS.map(p => `<option value="${p.id}" title="${escapeHtml(p.trade)}">Force ${escapeHtml(p.label)}</option>`).join('')}
                            </select>
                        </div>`;
                    card.innerHTML = `
                        <div style="position:absolute;top:0;left:0;right:0;height:2px;background:${escapeHtml(ct.color)};border-radius:12px 12px 0 0;"></div>
                        <div style="display:flex;align-items:center;justify-content:space-between;gap:0.5rem;padding-top:0.15rem;">
                            <div style="display:flex;align-items:center;gap:0.55rem;">
                                <span style="font-size:0.72rem;font-weight:800;color:${escapeHtml(ct.color)};background:rgba(255,255,255,0.05);width:36px;height:36px;border-radius:9px;display:flex;align-items:center;justify-content:center;">${escapeHtml(ct.label || 'NET')}</span>
                                <div>
                                    <div style="font-size:0.82rem;font-weight:700;color:${escapeHtml(ct.color)};">${escapeHtml(ct.type)}</div>
                                    <div style="font-size:0.7rem;color:var(--text2);font-family:monospace;">${escapeHtml(info.ip || 'Unknown')}</div>
                                </div>
                            </div>
                            <div id="dur-${escapeHtml(id)}" style="font-size:0.7rem;font-weight:600;background:rgba(255,255,255,0.07);padding:0.2rem 0.55rem;border-radius:20px;color:var(--text2);font-variant-numeric:tabular-nums;">${escapeHtml(dur)}</div>
                        </div>
                          <div style="display:flex;align-items:center;justify-content:space-between;background:rgba(0,0,0,0.3);padding:0.45rem 0.65rem;border-radius:7px;">
                              <div style="display:flex;align-items:center;gap:0.35rem;">
                                  <div class="dc-state-dot" style="width:6px;height:6px;border-radius:50%;background:${isNativeUdp || info.sessionId === 'native-android' ? '#10b981' : '#f59e0b'};box-shadow:0 0 8px ${isNativeUdp || info.sessionId === 'native-android' ? '#10b981' : '#f59e0b'};"></div>
                                  <span class="dc-state-label" style="font-size:0.7rem;color:var(--text2);font-weight:600;">${isNativeUdp ? 'Streaming UDP Audio' : (info.sessionId === 'native-android' ? 'Native WebSocket Bypass' : 'Negotiating...')}</span>
                              </div>
                              <div style="display:flex;align-items:center;gap:0.4rem;">
                                  <span class="sync-badge" style="font-size:0.65rem;color:${badgeColor};font-weight:700;background:${badgeBg};padding:0.15rem 0.45rem;border-radius:4px;border:1px solid ${badgeColor}40;font-variant-numeric:tabular-nums;">${badgeText}</span>
                                  ${isNativeUdp ? '' : `<button data-viewer-id="${escapeHtml(id)}" onclick="kickListener(this.getAttribute('data-viewer-id'))" style="background:rgba(239,68,68,0.15);border:1px solid rgba(239,68,68,0.35);color:#f87171;padding:0.2rem 0.55rem;border-radius:5px;font-size:0.68rem;font-weight:600;cursor:pointer;">Kick</button>`}
                              </div>
                          </div>
                          <div id="netstats-${escapeHtml(id)}" style="font-size:0.68rem;color:var(--teal);font-family:monospace;background:rgba(255,255,255,0.02);padding:0.35rem 0.65rem;border-radius:6px;border:1px solid rgba(34,211,238,0.15);font-variant-numeric:tabular-nums;">
                              ${escapeHtml(nativeStatLine)}
                          </div>
                          ${controlsHtml}`;
                    map.appendChild(card);
                } else {
                    const durEl = card.querySelector(`#dur-${CSS.escape(id)}`);
                    if (durEl) durEl.textContent = dur;
                    const badgeEl = card.querySelector('.sync-badge') as HTMLElement | null;
                    if (badgeEl) {
                        badgeEl.textContent = badgeText;
                        badgeEl.style.color = badgeColor;
                        badgeEl.style.background = badgeBg;
                        badgeEl.style.borderColor = `${badgeColor}40`;
                    }
                    if (isNativeUdp) {
                        const statsEl = card.querySelector(`#netstats-${CSS.escape(id)}`);
                        if (statsEl) statsEl.textContent = nativeStatLine;
                    }
                }
            }
        }

        async function kickListener(viewerId) {
            const info = listenerRegistry.get(viewerId);
            const ok = await confirmDialog({
                title: 'Disconnect this device?',
                message: `${info?.ip || viewerId} will stop receiving audio immediately and has ` +
                    'to reconnect with the session PIN.',
                confirmLabel: 'Disconnect',
                destructive: true,
            });
            if (!ok) return;
            socket.emit('kick-viewer', { viewerId, token: broadcasterToken });
            cleanupPeerRTC(viewerId);
            listenerRegistry.delete(viewerId);
            renderListenerMap();
        }

        function sendDspOverride(viewerId, gainDb, profile) {
            const linearGain = Math.pow(10, (gainDb || 0) / 20);
            socket.emit('dsp-override', { receiverId: viewerId, gain: linearGain, profile: profile || 'auto', token: broadcasterToken });
        }

        async function disconnectAllListeners() {
            if (listenerRegistry.size === 0) return;
            const count = listenerRegistry.size;
            const ok = await confirmDialog({
                title: `Disconnect all ${count} devices?`,
                message: 'Every listener stops receiving audio immediately. The broadcast keeps ' +
                    'running, so they can reconnect with the same PIN.',
                confirmLabel: `Disconnect all ${count}`,
                destructive: true,
            });
            if (!ok) return;
            for (const [id] of listenerRegistry) { socket.emit('kick-viewer', { viewerId: id, token: broadcasterToken }); cleanupPeerRTC(id); }
            listenerRegistry.clear();
            renderListenerMap();
        }

        socket.on('viewer-joined', async ({ viewerId, sessionId, viewerIp, connType, clientPubKey }) => {
            listenerRegistry.set(viewerId, { sessionId, ip: viewerIp, connType, joinedAt: Date.now(), clientPubKey });
            renderListenerMap();
            if (!isStreaming) return;
            // A fresh viewer-joined for a viewerId we already have means the receiver tore down
            // and rejoined on the SAME signaling socket (e.g. manual disconnect  reconnect, which
            // never drops the socket, so socket.id / viewerId is unchanged). The old peer's
            // DataChannel can still read 'open' for several seconds because WebRTC/DTLS teardown
            // lags  the previous `if (open) return` early-out trusted that stale state and never
            // rebuilt, leaving the receiver stuck on "waiting for audio stream". Always tear down
            // any existing peer first (same discipline as viewer-reconnected below), then rebuild.
            if (peerConnections.has(viewerId) || dataChannels.has(viewerId)) {
                cleanupPeerRTC(viewerId);
            }
            await setupPeerForViewer(viewerId);
        });

        socket.on('viewer-reconnected', async ({ oldViewerId, newViewerId, sessionId, viewerIp, connType, clientPubKey }) => {
            const oldData = listenerRegistry.get(oldViewerId) || {};
            listenerRegistry.delete(oldViewerId);
            listenerRegistry.set(newViewerId, {
                sessionId,
                ip: viewerIp || oldData.ip,
                connType: connType || oldData.connType,
                joinedAt: oldData.joinedAt || Date.now(),
                clientPubKey: clientPubKey || oldData.clientPubKey
            });
            cleanupPeerRTC(oldViewerId);
            renderListenerMap();
            if (!isStreaming) return;
            await setupPeerForViewer(newViewerId);
        });

        socket.on('viewer-reconnect-request', async ({ viewerId, viewerIp, connType }) => {
            console.log(`[ICE] Viewer ${viewerId} (${viewerIp}) requested an ICE restart (likely from a mobile tab wake or unlock). Renegotiating...`);
            if (peerConnections.has(viewerId)) {
                const pc = peerConnections.get(viewerId);
                try {
                    let offer = await pc.createOffer({ iceRestart: true });
                    offer.sdp = forceAudiophileOpus(offer.sdp);
                    await pc.setLocalDescription(offer);
                    socket.emit('broadcaster-offer', { target: viewerId, offer, token: broadcasterToken });
                } catch (e) {
                    console.error('[ICE] viewer-reconnect-request renegotiation failed:', e);
                    setupPeerForViewer(viewerId);
                }
            } else {
                await setupPeerForViewer(viewerId);
            }
        });

        socket.on('request-offer', async ({ sender, target }) => {
            const viewerId = sender || target;
            if (!viewerId) return;
            console.log(`[Signaling] Direct offer requested by viewer: ${viewerId}`);
            if (isStreaming) {
                await setupPeerForViewer(viewerId);
            }
        });

        function injectCandidateWithLAN(pc, cand, senderIp) {
            if (!pc || !cand) return;
            pc.addIceCandidate(cand).catch(e => console.error('ICE Error:', e));
            if (senderIp && senderIp !== 'localhost' && senderIp !== '127.0.0.1' && typeof cand.candidate === 'string') {
                if (cand.candidate.includes('.local') || cand.candidate.includes('typ host') || cand.candidate.includes('typ srflx')) {
                    try {
                        const parts = cand.candidate.split(' ');
                        if (parts.length >= 8 && parts[6] === 'typ') {
                            const port = parts[5];
                            const priority = parts[3] || '2122260223';
                            const syntheticStr = `candidate:9999 1 udp ${priority} ${senderIp} ${port} typ host generation 0`;
                            const synthCand = new RTCIceCandidate({ candidate: syntheticStr, sdpMid: cand.sdpMid, sdpMLineIndex: cand.sdpMLineIndex });
                            pc.addIceCandidate(synthCand).catch(e => console.warn('[LAN Candidate] Synthetic LAN candidate rejected:', e));
                        } else {
                            console.warn('[LAN Candidate] Unrecognized SDP candidate grammar, skipping synthetic LAN candidate construction:', cand.candidate);
                        }
                    } catch (err) {
                        console.warn('[LAN Candidate] Failed to parse and inject synthetic LAN candidate:', err, cand.candidate);
                    }
                }
            }
        }

        socket.on('viewer-answer', async ({ sender, answer, senderIp }) => {
            const pc = peerConnections.get(sender);
            if (pc) {
                await pc.setRemoteDescription(answer);
                if (pendingIceCandidates.has(sender)) {
                    const queue = pendingIceCandidates.get(sender);
                    while (queue.length > 0) { const item = queue.shift(); injectCandidateWithLAN(pc, item.cand, item.senderIp || senderIp); }
                }
            }
        });

        socket.on('ice-candidate', ({ sender, candidate, senderIp }) => {
            const pc = peerConnections.get(sender);
            if (pc && candidate) {
                if (pc.remoteDescription && pc.remoteDescription.type) { injectCandidateWithLAN(pc, candidate, senderIp); }
                else { if (!pendingIceCandidates.has(sender)) pendingIceCandidates.set(sender, []); pendingIceCandidates.get(sender).push({ cand: candidate, senderIp }); }
            }
        });

        async function setupPeerForViewer(viewerId) {
            const info = listenerRegistry.get(viewerId);
            if (info && info.sessionId === 'native-android') {
                if (!fallbackViewerIds.includes(viewerId)) {
                    fallbackViewerIds.push(viewerId);
                }
                return; // Native Android apps do not use WebRTC, rely purely on targeted websocket chunks
            }

            if (peerConnections.has(viewerId)) { cleanupPeerRTC(viewerId); }
            const pc = new RTCPeerConnection(rtcConfig);
            peerConnections.set(viewerId, pc);
            const dc = pc.createDataChannel('lossless-audio', {
                ordered: false,       // P3: false = real-time datagram semantics without head-of-line blocking
                maxRetransmits: 0,
                priority: 'high'      // Option D: High priority RTP queue
            });
            dc.binaryType = 'arraybuffer';
            dc.onopen = () => {
                updateListenersMetric();
                // P14: Update card status dot to show actual DC state
                const card = document.getElementById('listener-' + viewerId);
                const dot = card?.querySelector('.dc-state-dot');
                const lbl = card?.querySelector('.dc-state-label');
                if (dot) dot.style.background = 'var(--teal)';
                if (lbl) lbl.textContent = 'UDP DataChannel Open';
            };
            dc.onclose = () => {
                cleanupPeerRTC(viewerId);
                // P14: Update card status dot on close
                const card = document.getElementById('listener-' + viewerId);
                const dot = card?.querySelector('.dc-state-dot');
                const lbl = card?.querySelector('.dc-state-label');
                if (dot) dot.style.background = '#ef4444';
                if (lbl) lbl.textContent = 'TCP Fallback';
            };
            dataChannels.set(viewerId, dc);
            setupWebTransportForViewer(viewerId, listenerRegistry.get(viewerId)?.sessionId);
            pc.onicecandidate = (event) => { if (event.candidate) socket.emit('ice-candidate', { target: viewerId, candidate: event.candidate, token: broadcasterToken }); };
            pc.onconnectionstatechange = () => { if (['disconnected', 'failed', 'closed'].includes(pc.connectionState)) cleanupPeerRTC(viewerId); };
            let offer = await pc.createOffer();
            offer.sdp = forceAudiophileOpus(offer.sdp);
            await pc.setLocalDescription(offer);
            
            let encryptedMasterKey = null;
            let broadcasterPubKey = null;
            if (info && info.clientPubKey && typeof dspKernelInited !== 'undefined' && dspKernelInited) {
                try {
                    const clientPubBytes = new Uint8Array(atob(info.clientPubKey).split('').map(c => c.charCodeAt(0)));
                    const ecdh = new EcdhKeypair();
                    const sharedSecret = ecdh.derive_shared_secret(clientPubBytes);
                    
                    const encKey = encrypt_master_key(sharedSecret, sessionMasterKey);
                    encryptedMasterKey = btoa(String.fromCharCode(...encKey));
                    broadcasterPubKey = btoa(String.fromCharCode(...ecdh.get_public_key()));
                    ecdh.free();
                } catch(e) {
                    console.error("ECDH derivation failed for viewer", viewerId, e);
                }
            }
            
            socket.emit('broadcaster-offer', { target: viewerId, offer, token: broadcasterToken, encryptedMasterKey, broadcasterPubKey });
        }

        async function setupWebTransportForViewer(viewerId, sessionId) {
            // Deprecated: Server multiplexes WT datagrams via AppState PIN.
        }

        async function setupGlobalWebTransport() {
            if (typeof WebTransport === 'undefined' || globalWebTransportSession) return;
            try {
                const wtUrl = `https://${window.location.hostname || 'localhost'}:4433/transport/${activeRoomPin || 'sync'}/broadcaster?role=broadcaster`;
                globalWebTransportSession = new WebTransport(wtUrl);
                await globalWebTransportSession.ready;
                globalWebTransportWriter = globalWebTransportSession.datagrams.writable.getWriter();
                logEvent('INFO', 'Tier 2 WebTransport (QUIC Datagrams) Broadcaster connection established!');
            } catch (e) {
                // WebTransport Datagram negotiation not supported or server rejected
                globalWebTransportSession = null;
                globalWebTransportWriter = null;
            }
        }

        function cleanupPeerRTC(viewerId) {
            if (dataChannels.has(viewerId)) { try { dataChannels.get(viewerId).close(); } catch (e) { } dataChannels.delete(viewerId); }
            if (peerConnections.has(viewerId)) { try { peerConnections.get(viewerId).close(); } catch (e) { } peerConnections.delete(viewerId); }
            pendingIceCandidates.delete(viewerId);
            updateListenersMetric();
        }

        function removeViewer(viewerId) {
            cleanupPeerRTC(viewerId);
            listenerRegistry.delete(viewerId);
            renderListenerMap();
        }

        socket.on('viewer-disconnected', ({ viewerId }) => { removeViewer(viewerId); });

        socket.on('network-stats', (data) => {
            if (!data || !data.viewerId) return;
            const info = listenerRegistry.get(data.viewerId);
            if (info) {
                info.netStats = data;
                const statsEl = document.getElementById(`netstats-${data.viewerId}`);
                if (statsEl) {
                    // C3/U2: the "Dedup" figure came from a `hitlessDedup` field the
                    // receiver defaulted to 0 and nothing ever produced. The receiver's
                    // buffer depth is real and is what a broadcaster actually needs to
                    // see, so it takes that slot.
                    const bufTxt = typeof data.bufferMs !== 'undefined' ? ` | Buffer: ${escapeHtml(String(data.bufferMs))}ms` : '';
                    const pqsTxt = typeof data.pqs !== 'undefined' ? ` | QoS: ${escapeHtml(String(data.pqs))}` : '';
                    statsEl.innerHTML = `RTT: ${escapeHtml(String(data.rtt || 0))}ms | Jitter: ${escapeHtml(String(data.jitter || 0))}ms | Loss: ${Math.round((data.burstLossRate || 0) * 100)}%${bufTxt}${pqsTxt}`;
                }
            }
            if (extractorNode && extractorNode.port) {
                extractorNode.port.postMessage({ command: 'network-stats', stats: data });
            }
        });

        socket.on('signal-error', ({ code, message }) => {
            console.warn(`[Signaling Error] ${code}: ${message}`);
        });

        socket.on('role-error', ({ message }) => {
            console.warn(`[Role Error] ${message}`);
        });

        socket.on('request-offer', async ({ sender }) => {
            if (!sender) return;
            console.log(`[Signaling] Receiver ${sender} requested WebRTC SDP offer, setting up peer...`);
            setupPeerForViewer(sender);
        });

        socket.on('request-ice-restart', async ({ sender }) => {
            if (!sender || !peerConnections.has(sender)) return;
            const pc = peerConnections.get(sender);
            try {
                console.log(`[ICE] Received restart request from viewer ${sender}. Initiating iceRestart offer...`);
                let offer = await pc.createOffer({ iceRestart: true });
                offer.sdp = forceAudiophileOpus(offer.sdp);
                await pc.setLocalDescription(offer);
                socket.emit('broadcaster-offer', { target: sender, offer, token: broadcasterToken });
            } catch (e) {
                console.error('[ICE] Restart negotiation failed:', e);
                setupPeerForViewer(sender);
            }
        });

        socket.on('signal-error', ({ code, message }) => {
            console.error(`[Signaling Error] ${code}: ${message}`);
            const st = document.getElementById('statusText'); if (st) st.textContent = `Signaling Error: ${message}`;
        });

        socket.on('role-error', ({ message }) => {
            console.error(`[Role Error] ${message}`);
            const st = document.getElementById('statusText'); if (st) st.textContent = `Role Error: ${message}`;
        });

        /**
         * Tier 4 Fallback: Audiophile SDP Injection
         * Forces WebRTC to stream Opus at max 510kbps, stereo, CBR with FEC enabled.
         */
        function forceAudiophileOpus(sdp) {
            if (!sdp) return sdp;
            // Find the Opus payload type
            const rtpMatch = sdp.match(/a=rtpmap:(\d+)\s+opus\/48000/i);
            if (!rtpMatch) return sdp;
            const pt = rtpMatch[1];
            // Replace or append fmtp parameters for this payload type
            const fmtpRegex = new RegExp(`a=fmtp:${pt}\\s+(.*)`);
            if (fmtpRegex.test(sdp)) {
                return sdp.replace(fmtpRegex, `a=fmtp:${pt} stereo=1;sprop-stereo=1;maxaveragebitrate=510000;cbr=1;useinbandfec=1`);
            } else {
                return sdp + `\r\na=fmtp:${pt} stereo=1;sprop-stereo=1;maxaveragebitrate=510000;cbr=1;useinbandfec=1\r\n`;
            }
        }

        async function updateListenersMetric() {
            let apiCount = 0;
            try {
                const pinParam = activeRoomPin ? `?pin=${encodeURIComponent(activeRoomPin)}` : '';
                const res = await fetch(`${serverBaseUrl}/api/listeners${pinParam}`);
                if (res.ok) {
                    const data = await res.json();
                    const list = Array.isArray(data.listeners) ? data.listeners : [];
                    const details = Array.isArray(data.listener_details) ? data.listener_details : [];
                    const groupDelayMs = data.group_stats?.group_delay_ms ?? 0;
                    apiCount = list.length;
                    lastApiListenerCount = apiCount;

                    const seenNativeIds = new Set<string>();
                    if (details.length > 0) {
                        for (const d of details) {
                            const id = `native-${d.ip || d.addr}`;
                            seenNativeIds.add(id);
                            const existing = listenerRegistry.get(id);
                            const isLocal = d.ip === '127.0.0.1' || d.ip === '::1';
                            listenerRegistry.set(id, {
                                sessionId: 'native-udp',
                                ip: d.ip || d.addr,
                                port: d.port || 41234,
                                connType: {
                                    icon: 'UDP',
                                    type: isLocal ? 'Local Relay Peer' : 'Android / Native UDP',
                                    label: 'UDP',
                                    color: isLocal ? '#a78bfa' : '#22d3ee',
                                },
                                joinedAt: existing?.joinedAt || (Date.now() - Math.max(0, Number(d.age_s) || 0) * 1000),
                                netStats: {
                                    netJitterMs: Number(d.net_jitter_ms) || 14,
                                    budgetMs: Number(d.budget_ms) || 16,
                                    groupDelayMs,
                                },
                            });
                        }
                    } else {
                        for (const addr of list) {
                            const host = String(addr).split(':')[0] || String(addr);
                            const port = Number(String(addr).split(':')[1] || 41234);
                            const id = `native-${host}`;
                            seenNativeIds.add(id);
                            const existing = listenerRegistry.get(id);
                            const isLocal = host === '127.0.0.1' || host === '::1';
                            listenerRegistry.set(id, {
                                sessionId: 'native-udp',
                                ip: host,
                                port,
                                connType: {
                                    icon: 'UDP',
                                    type: isLocal ? 'Local Relay Peer' : 'Android / Native UDP',
                                    label: 'UDP',
                                    color: isLocal ? '#a78bfa' : '#22d3ee',
                                },
                                joinedAt: existing?.joinedAt || Date.now(),
                                netStats: { netJitterMs: 14, budgetMs: groupDelayMs || 16, groupDelayMs },
                            });
                        }
                    }
                    for (const [k, v] of Array.from(listenerRegistry.entries())) {
                        if (v?.sessionId === 'native-udp' && !seenNativeIds.has(k)) {
                            listenerRegistry.delete(k);
                        }
                    }
                    renderListenerMap();

                    if (isStreaming) {
                        const liveKbps = nativeLiveTelemetry?.bitrateKbps
                            || nominalBitrateKbps(activeNativeSession?.format || (document.getElementById('audioFormat') as HTMLSelectElement)?.value || 'auto', lastLiveSampleRateHz);
                        const kbps = (apiCount > 0 || listenerRegistry.size > 0) ? `${liveKbps} kbps` : '0 kbps';
                        const mb = document.getElementById('metricBitrate');
                        if (mb && (activeNativeSession?.active || mb.textContent === '0 kbps' || mb.textContent === '-')) {
                            mb.textContent = kbps;
                            const bb = document.getElementById('barBitrate');
                            if (bb) bb.textContent = kbps;
                        }
                    }
                }
            } catch (_) {}
            const count = Math.max(listenerRegistry.size, apiCount);
            const ml = document.getElementById('metricListeners');
            if (ml) ml.textContent = String(count);
            const bl = document.getElementById('barListeners');
            if (bl) bl.textContent = String(count);
            const lb = document.getElementById('listenerCountBadge');
            if (lb) lb.textContent = String(count);
            const st = document.getElementById('statusText');
            const ring = document.getElementById('statusRing');
            if (isStreaming && st && count > 0 && (st.textContent?.startsWith('BROADCASTING LIVE') || st.textContent?.startsWith('Connecting'))) {
                st.textContent = count === 1 ? 'BROADCASTING LIVE — 1 receiver' : `BROADCASTING LIVE — ${count} receivers`;
                if (ring) ring.style.background = 'var(--teal)';
            }
        }

        // Non-blocking notice shown when the browser/OS could not honor the requested sample
        // rate and delivered a lower one instead.
        //
        // C5/U4: this used to be a second, hand-rolled toast implementation — its own fixed
        // banner, its own fade timer, `role="status"` but no `aria-live`, and `innerHTML`.
        // It is now one call into the shared surface, keyed so a rate renegotiation replaces
        // the previous notice rather than stacking a second one under it.
        function showSampleRateNotice(requestedHz, achievedHz) {
            const fmt = hz => hz >= 1000 ? `${(hz / 1000).toLocaleString()} kHz` : `${hz} Hz`;
            notify({
                title: 'Sample rate adjusted:',
                message: `your browser or OS did not support ${fmt(requestedHz)}, so capture is ` +
                    `running at ${fmt(achievedHz)}. This is a hardware limit, not a bug — audio ` +
                    'is still bit-perfect at the delivered rate.',
                level: 'warn',
                dedupeKey: 'sampleRateNotice',
            });
        }
        
        // Attach click handler!
        document.getElementById('startBtn').onclick = startBroadcast;

        async function startBroadcast() {
            if (isStreaming) return;

            if (!dspKernelInited) {
                try {
                    await dspInit(dspKernelUrl() + '?v=21');
                    dspKernelInited = true;
                } catch(e) {
                    console.error("Failed to init dsp-kernel on main thread for ECDH", e);
                }
            }

            // Generate a fresh session master key for ChaCha20Poly1305 E2EE
            sessionMasterKey = new Uint8Array(32);
            crypto.getRandomValues(sessionMasterKey);
            sessionMasterKeyHex = Array.from(sessionMasterKey).map(b => b.toString(16).padStart(2, '0')).join('');

            const nativeToggle = document.getElementById('nativeDesktopBypass') as HTMLInputElement;
            if (nativeToggle && nativeToggle.checked) {
                const b = document.getElementById('startBtn') as HTMLButtonElement;
                if (b) { b.disabled = true; b.innerHTML = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polygon points="5 3 19 12 5 21 5 3"></polygon></svg> STARTING NATIVE...'; }
                try {
                    const pin = (document.getElementById('customPinInput') as HTMLInputElement)?.value || '00000000';
                    const format = (document.getElementById('audioFormat') as HTMLSelectElement)?.value || 'opus';
                    const transport = (document.getElementById('transportProtocol') as HTMLSelectElement)?.value || 'udp';
                    const sourceType = (document.getElementById('sourceType') as HTMLSelectElement)?.value || 'system';
                    let sourcePid: number | null = null;
                    // For Native Direct LAN / UDP bypass, keep unencrypted so native Android receivers decode instantly without WebRTC handshake
                    const activeKey = null;
                    const result = await invoke('start_native_audio', { 
                        pin: pin, 
                        format: format, 
                        transport: transport, 
                        keyHex: activeKey,
                        sourceType: sourceType,
                        sourcePid: sourcePid
                    });
                    console.log("[Native] Started:", result);
                    applyNativeAudioUiState({ active: true, pin, format, transport });
                } catch (e) {
                    console.error("[Native] Failed to start native audio:", e);
                    notifyError(e.message || JSON.stringify(e) || String(e), 'Native audio failed to start');
                    if (b) { b.innerHTML = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polygon points="5 3 19 12 5 21 5 3"></polygon></svg> Start Broadcast'; b.disabled = false; }
                }
                return;
            }

            const b = document.getElementById('startBtn') as HTMLButtonElement;
            if (b) { b.disabled = true; b.innerHTML = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polygon points="5 3 19 12 5 21 5 3"></polygon></svg> STARTING...'; }
            
            if (socket && socket.connected) {
                socket.emit('client-debug', { msg: "startBroadcast clicked", sourceType: (document.getElementById('sourceType') as HTMLSelectElement).value });
            }

            try {
                const sourceType = document.getElementById('sourceType').value;
                const rawAudioFormat = document.getElementById('audioFormat').value;
                const audioFormat = rawAudioFormat === 'auto' ? 'int24' : rawAudioFormat;
                const sampleRateMode = document.getElementById('sampleRateMode').value;

                // Adaptive quality ceiling: remember the user's chosen format so the adaptive
                // ladder can recover UP to it once the network is healthy again (it only ever
                // stepped down before, so a brief glitch permanently degraded quality).
                window._preferredFormat = audioFormat;
                window._adaptiveGoodTicks = 0;

                let resolvedSampleRate = null;
                let requestedSampleRate = null;   // what the user asked for (null = OS-native / no preference)
                // Descending ladder of high-res rates to probe. The browser either throws
                // NotSupportedError for an unavailable rate or clamps AudioContext.sampleRate to
                // a different value  so we check the ACHIEVED rate, not just that construction
                // succeeded, and step down one rung at a time instead of jumping straight to 192k.
                const RATE_LADDER = [768000, 384000, 192000, 96000, 48000];
                let rateCandidates = null;
                if (sampleRateMode === 'auto-max') {
                    requestedSampleRate = 768000;
                    rateCandidates = RATE_LADDER;
                } else if (sampleRateMode !== 'native' && sampleRateMode !== 'esports') {
                    requestedSampleRate = parseInt(sampleRateMode);
                    // Try the exact requested rate first, then gracefully degrade through lower
                    // rungs (so an explicit 768kHz pick no longer aborts the whole broadcast).
                    rateCandidates = [requestedSampleRate, ...RATE_LADDER.filter(r => r < requestedSampleRate)];
                }
                if (rateCandidates) {
                    for (const rate of rateCandidates) {
                        try {
                            const testCtx = new AudioContext({ sampleRate: rate });
                            const achieved = testCtx.sampleRate;
                            await testCtx.close();
                            if (achieved) { resolvedSampleRate = achieved; break; }
                        } catch (e) { /* rate unsupported  try the next lower rung */ }
                    }
                }

                const targetSampleRate = resolvedSampleRate || { ideal: 48000 };
                const audioConstraints = { echoCancellation: false, noiseSuppression: false, autoGainControl: false, channelCount: { ideal: 2 }, sampleRate: targetSampleRate, sampleSize: { ideal: 32 }, latency: 0 };

                if (sourceType === 'display') {
                    try { mediaStream = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: audioConstraints, systemAudio: 'include' }); }
                    catch (e) { mediaStream = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: true }); }
                    if (!mediaStream.getAudioTracks() || mediaStream.getAudioTracks().length === 0) { if (mediaStream) mediaStream.getTracks().forEach(t => t.stop()); throw new Error("No audio track detected! Check 'Share tab audio' in the dialog."); }
                    mediaStream.getVideoTracks().forEach(track => track.stop());
                } else {
                    const selectedDeviceId = document.getElementById('audioDeviceSelect').value;
                    if (selectedDeviceId && selectedDeviceId !== 'default') audioConstraints.deviceId = { exact: selectedDeviceId };
                    try { mediaStream = await navigator.mediaDevices.getUserMedia({ audio: audioConstraints }); }
                    catch (e) {
                        console.info('[Broadcaster] Primary getUserMedia failed, retrying with relaxed constraints:', e.name, e.message);
                        const fb = { echoCancellation: false, noiseSuppression: false, autoGainControl: false, channelCount: 2, latency: 0 };
                        if (selectedDeviceId && selectedDeviceId !== 'default') fb.deviceId = selectedDeviceId;
                        mediaStream = await navigator.mediaDevices.getUserMedia({ audio: fb });
                    }
                    if (!mediaStream || mediaStream.getAudioTracks().length === 0) {
                        if (socket) socket.emit('client-debug', { msg: "Stream empty or no tracks!" });
                        throw new Error('No audio track available from constraints.');
                    }
                    const track = mediaStream.getAudioTracks()[0];
                    if (socket) socket.emit('client-debug', { msg: "Stream acquired", track: track.label });
                }

                // Auto-match the SOURCE: on an auto mode, read the captured track's real
                // sample rate/channels and lock the AudioContext to it so there's no hidden
                // OS-mixer resample. The user never has to pick a rate  we adopt the source's.
                let sourceTrackRate = null;
                try {
                    const at = mediaStream.getAudioTracks()[0];
                    const settings = at && at.getSettings ? at.getSettings() : null;
                    if (settings && settings.sampleRate) sourceTrackRate = settings.sampleRate;
                } catch (e) { /* getSettings unsupported  fall back to negotiated rate */ }

                const ctxOptions = { latencyHint: 0 };
                if (resolvedSampleRate) {
                    ctxOptions.sampleRate = resolvedSampleRate;
                } else if ((sampleRateMode === 'native' || sampleRateMode === 'auto') && sourceTrackRate) {
                    // No explicit rate picked  follow the source track's own rate.
                    ctxOptions.sampleRate = sourceTrackRate;
                }
                try {
                    audioCtx = new AudioContext(ctxOptions);
                } catch (e) {
                    // Browser rejected the exact rate  retry letting it negotiate its default.
                    audioCtx = new AudioContext({ latencyHint: 0 });
                }

                const source = audioCtx.createMediaStreamSource(mediaStream);
                source.channelCount = 2; source.channelCountMode = 'explicit'; source.channelInterpretation = 'discrete';

                splitterNode = audioCtx.createChannelSplitter(2);
                analyserLeft = audioCtx.createAnalyser();
                analyserRight = audioCtx.createAnalyser();
                analyserLeft.fftSize = 2048; analyserRight.fftSize = 2048;
                source.connect(splitterNode);
                splitterNode.connect(analyserLeft, 0);
                splitterNode.connect(analyserRight, 1);

                await audioCtx.audioWorklet.addModule(extractorUrl, { type: 'module' });
                // CRYPTO-02: the SSRC salts this session's HKDF key derivation as
                // well as sitting in every AEAD nonce, so two senders drawing the
                // same one share a keystream. It is drawn here rather than inside
                // the worklet because `crypto` is not exposed in
                // AudioWorkletGlobalScope — the worklet's own fallback is
                // `Math.random()`, which is uniform enough for collisions but is not
                // a CSPRNG. Zero is skipped: it is the value the constructor used to
                // omit, so it reads as "unset" in packet captures.
                const ssrcBytes = new Uint32Array(1);
                crypto.getRandomValues(ssrcBytes);
                const ssrc = (ssrcBytes[0] || 1) >>> 0;
                extractorNode = new AudioWorkletNode(audioCtx, 'pcm-extractor', {
                    numberOfInputs: 1, numberOfOutputs: 1, outputChannelCount: [2],
                    channelCount: 2, channelCountMode: 'explicit', channelInterpretation: 'discrete',
                    processorOptions: { mode: audioFormat, sampleRate: audioCtx.sampleRate, ssrc, batchSize: (sampleRateMode === 'instant' || sampleRateMode === 'zero') ? 24 : (sampleRateMode === 'esports' || sampleRateMode === 'ultra-fast') ? 48 : 60 }
                });
                // CF-5: `profile: sampleRateMode` used to ride both this message and the
                // constructor's processorOptions above. The extractor worklet has no
                // reader for it — the string `profile` does not occur in
                // PCMExtractorWorklet.ts at all — so the sender's whole sampleRateMode
                // vocabulary reached the audio path only through `batchSize`, which is
                // computed here and passed explicitly. Nothing is lost by dropping the
                // name; what is gained is that the setter surface stops advertising a
                // control the consumer cannot bind.
                extractorNode.port.postMessage({ mode: audioFormat, sampleRate: audioCtx.sampleRate });

                // There is deliberately no SharedArrayBuffer ring here any more.
                // The shipped extractor worklet (src/audio/PCMExtractorWorklet.ts)
                // has no SAB producer — the one that did lived in a worklet that is
                // no longer loaded — so allocating one and then gating packet
                // delivery on its existence meant that on any cross-origin-isolated
                // page (i.e. wherever SharedArrayBuffer works) `_broadcasterRingBuffer`
                // was truthy, the fallback branch below was skipped, and the browser
                // broadcast sent no audio at all. Packets arrive as transferable
                // ArrayBuffers instead.
                
                fetch('/wasm-pcm-extractor/wasm-pcm-extractor_bg.wasm?v=21').then(res => res.arrayBuffer()).then(wasmBytes => {
                    if (extractorNode && extractorNode.port) {
                        extractorNode.port.postMessage({ command: 'init-dsp-kernel', wasmBytes });
                        extractorNode.port.postMessage({ command: 'set-e2ee-key', key: sessionMasterKeyHex });
                    }
                }).catch(e => console.warn('wasm-pcm-extractor.wasm fetch failed:', e));
                
                let packetCount = 0;
                const _reusableFallbackViewerIds: string[] = [];
                const _targetedMsgObj: { target: string; chunk: ArrayBuffer; path?: string; token?: string } = {
                    target: '',
                    chunk: null as any,
                    token: broadcasterToken
                };

                const sendAudioPacketToListeners = (packet: any) => {
                    if (!isStreaming) return;
                    
                    try {
                        if (isVisualizerActive && !animFrameId && document.visibilityState === 'visible') { startVisualizer(); }
                    } catch(e) {
                        if (socket && packetCount % 500 === 0) socket.emit('client-debug', { msg: "startVisualizer threw in hot loop", err: e.message });
                    }
                    
                    if (!packet) {
                        if (socket && packetCount % 500 === 0) socket.emit('client-debug', { msg: "packet is null" });
                        return;
                    }
                    if (packet instanceof Uint8Array) {
                        packet = packet.buffer;
                    }
                    if (!(packet instanceof ArrayBuffer)) {
                        if (socket && packetCount % 500 === 0) socket.emit('client-debug', { 
                            msg: "packet is NOT ArrayBuffer", 
                            type: typeof packet,
                            ctor: packet?.constructor?.name,
                            byteLength: packet?.byteLength,
                            isUint8Array: packet instanceof Uint8Array
                        });
                        return;
                    }
                    
                    packetCount++;
                    
                    const isSocketReady = socket && socket.connected && (!socket.io?.engine?.transport?.ws || socket.io.engine.transport.ws.bufferedAmount < 1024 * 1024);

                    // Tier 2 Global WebTransport push (multiplexes to WT browser viewers AND native UDP listeners)
                    let sentViaWt = false;
                    if (globalWebTransportWriter) {
                        try {
                            globalWebTransportWriter.write(packet);
                            sentViaWt = true;
                        } catch(e) {}
                    }

                    // Relay to Native Android UDP listeners via UDP-only server event when
                    // WebTransport isn't handling relay (avoids duplicating chunks over TCP WS
                    // to WebRTC browser viewers).
                    if (!sentViaWt && isSocketReady) {
                        socket.emit('audio-stream-chunk-udp', packet);
                    }

                    // WebRTC DataChannels for Web viewers not already served by WebTransport
                    _reusableFallbackViewerIds.length = 0;
                    if (!sentViaWt) {
                        for (const [viewerId] of listenerRegistry) {
                            const dc = dataChannels.get(viewerId);
                            let sentViaPrimary = false;
                            if (dc && dc.readyState === 'open') {
                                const maxBuf = (sampleRateMode === 'instant' || sampleRateMode === 'zero') ? 16384
                                    : (sampleRateMode === 'esports' || sampleRateMode === 'ultra-fast') ? 32768
                                        : (sampleRateMode === 'bluetooth' || sampleRateMode === 'max') ? 524288
                                            : 65536;
                                if (dc.bufferedAmount <= maxBuf) {
                                    try { dc.send(packet); sentViaPrimary = true; } catch (eDc) { }
                                } else {
                                    // If DataChannel is open but congested, drop instead of falling back to TCP HOL blocking.
                                    sentViaPrimary = true;
                                }
                            }
                            if (!sentViaPrimary) {
                                _reusableFallbackViewerIds.push(viewerId);
                            }
                        }
                    }
                    if (_reusableFallbackViewerIds.length > 0 && isSocketReady) {
                        for (let vi = 0; vi < _reusableFallbackViewerIds.length; vi++) {
                            _targetedMsgObj.target = _reusableFallbackViewerIds[vi];
                            _targetedMsgObj.chunk = packet;
                            delete _targetedMsgObj.path;
                            _targetedMsgObj.token = broadcasterToken;
                            socket.emit('audio-stream-chunk-targeted', _targetedMsgObj);
                        }
                    }
                    totalBytesSent += packet.byteLength;
                };
                
                extractorNode.port.onmessage = (event) => {
                    // Audio packets arrive as transferred ArrayBuffers; everything
                    // else the worklet sends is a small status object.
                    if (event.data && event.data.byteLength) {
                        sendAudioPacketToListeners(event.data);
                        return;
                    }
                    if (event.data && event.data.type === 'CRYPTO_STATE') {
                        if (event.data.error) {
                            console.error('[Broadcaster] Room key rejected by extractor:', event.data.error);
                        }
                        if (socket) socket.emit('client-debug', { msg: `extractor encrypted=${event.data.encrypted}` });
                    }
                };

                source.connect(extractorNode);
                // W3C/Chrome WebAudio requirement: AudioWorklet nodes MUST be connected to the graph destination (or a sink connected to destination) or else Chrome suspends process()!
                const silentSink = audioCtx.createGain();
                silentSink.gain.value = 0; // Mute so we don't play local capture back to our own speakers
                extractorNode.connect(silentSink);
                silentSink.connect(audioCtx.destination);
                isStreaming = true;
                if (socket) socket.emit('client-debug', { msg: "AudioGraph setup complete, isStreaming=true" });
                
                try {
                    startVisualizer();
                } catch(e) {
                    if (socket) socket.emit('client-debug', { msg: "startVisualizer crashed!", err: e.message });
                }
                
                document.getElementById('startBtn').style.display = 'none';
                document.getElementById('stopBtn').style.display = 'flex';
                ['sourceType', 'audioFormat', 'sampleRateMode', 'audioDeviceSelect'].forEach(id => { const el = document.getElementById(id); if (el) el.disabled = true; });

                document.getElementById('statusRing').classList.add('live');
                // C2/M6: capture running is not the same as anything receiving. The
                // `stream-link-state` handler below replaces this the moment the sender
                // knows which it is; until then the honest word is "connecting".
                document.getElementById('statusText').textContent = 'Connecting to receiver…';
                const fmtLabels = { float64: `64-Bit Float / ${audioCtx.sampleRate}Hz`, float32: `32-Bit Float Native / ${audioCtx.sampleRate}Hz`, int24: `24-Bit PCM / ${audioCtx.sampleRate}Hz`, int16: `16-Bit PCM / ${audioCtx.sampleRate}Hz` };
                document.getElementById('metricFormat').textContent = fmtLabels[audioFormat] || `${audioFormat} / ${audioCtx.sampleRate}Hz`;

                // Surface a non-blocking notice when the achieved rate differs from what the user
                // requested (browser/OS rejected or clamped the high-res rate). Without this the
                // downgrade was silent  the real rate only showed up buried in the format label.
                if (requestedSampleRate && audioCtx.sampleRate !== requestedSampleRate) {
                    showSampleRateNotice(requestedSampleRate, audioCtx.sampleRate);
                }

                // Unconditionally register; server will sync current active receivers via 'viewer-joined'
                if (socket.disconnected) socket.connect();
                console.log('Connecting signaling socket...');
                socket.emit('join-broadcaster', { pin: activeRoomPin || document.getElementById('customPinInput')?.value?.trim() || undefined, token: broadcasterToken });
                for (const viewerId of listenerRegistry.keys()) {
                    setupPeerForViewer(viewerId);
                }

                startTelemetry();
                if (!listenerInterval) listenerInterval = setInterval(renderListenerMap, 1000);
                mediaStream.getTracks().forEach(track => { track.onended = () => stopBroadcast(); });
            } catch (err) {
                console.error('Failed to start audio capture:', err);
                stopBroadcast();
                notifyError(err.message || String(err), 'Audio capture could not start');
            }
        };

        document.getElementById('stopBtn').onclick = () => stopBroadcast();

        async function stopBroadcast() {
            // Unconditionally run cleanup to ensure UI is never stuck in "STARTING..." state
            const nativeToggle = document.getElementById('nativeDesktopBypass') as HTMLInputElement;
            if (nativeToggle && nativeToggle.checked) {
                try {
                    await invoke('stop_native_audio');
                } catch(e) {}
                applyNativeAudioUiState({ active: false, pin: '', format: '', transport: 'udp' });
                return;
            }

            isStreaming = false;
            if (listenerInterval) { clearInterval(listenerInterval); listenerInterval = null; } // P12: clear render loop
            if (sharedInterval) { clearInterval(sharedInterval); sharedInterval = null; }
            if (extractorNode) { try { extractorNode.port.postMessage({ command: 'stop' }); extractorNode.disconnect(); } catch (e) { } extractorNode = null; }
            if (audioCtx) { try { audioCtx.close(); } catch (e) { } audioCtx = null; }
            if (mediaStream) { mediaStream.getTracks().forEach(t => t.stop()); mediaStream = null; }
            for (const viewerId of peerConnections.keys()) cleanupPeerRTC(viewerId);
            listenerRegistry.clear();
            renderListenerMap();

            const startBtn = document.getElementById('startBtn') as HTMLButtonElement;
            if (startBtn) {
                startBtn.style.display = 'flex';
                startBtn.innerHTML = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polygon points="5 3 19 12 5 21 5 3"></polygon></svg> Start Broadcast';
                startBtn.disabled = false;
            }
            const stopBtn = document.getElementById('stopBtn');
            if (stopBtn) stopBtn.style.display = 'none';
            ['sourceType', 'audioFormat', 'sampleRateMode', 'audioDeviceSelect'].forEach(id => { const el = document.getElementById(id); if (el) el.disabled = false; });

            document.getElementById('statusRing').classList.remove('live');
            document.getElementById('statusText').textContent = 'Studio Offline';
            const qb = document.getElementById('qosBadge'); if (qb) qb.style.display = 'none';
            const hb = document.getElementById('hitlessBadge'); if (hb) hb.style.display = 'none';
            stopTelemetry(); stopVisualizer();
            document.getElementById('metricBitrate').textContent = '0 kbps';
            document.getElementById('barBitrate').textContent = '0 kbps';
            document.getElementById('vuBarLeft').style.width = '0%';
            document.getElementById('vuBarRight').style.width = '0%';
            document.getElementById('vuTextLeft').textContent = '- dB';
            document.getElementById('vuTextRight').textContent = '- dB';
            if (socket) socket.disconnect();
        }

        function startTelemetry() {
            totalBytesSent = 0; lastBytesSent = 0;
            if (statsInterval) clearTimeout(statsInterval);
            const runTelemetryTick = async () => {
                if (!isStreaming) return;
                const tickMs = (document.hidden || window.innerWidth <= 768) ? 3000 : 1000;
                const diff = totalBytesSent - lastBytesSent;
                const kbps = Math.round((diff * 8) / tickMs);
                const txt = `${kbps} kbps`;
                document.getElementById('metricBitrate').textContent = txt;
                document.getElementById('barBitrate').textContent = txt;
                lastBytesSent = totalBytesSent;
                updateListenersMetric();

                // Autonomous Closed-Loop QoS Controller & Ladder Evaluation across all transport channels
                const currentFormatElem = document.getElementById('audioFormat');
                const LADDER = ['int16', 'int24', 'float32', 'float64']; // ascending quality
                if (currentFormatElem && qosProfileState.autoQosActive && (peerConnections.size > 0 || listenerRegistry.size > 0)) {
                    let worstLoss = 0, worstRtt = 0, maxBuffered = 0, sampled = false;
                    for (const [, pc] of peerConnections) {
                        try {
                            const stats = await pc.getStats();
                            stats.forEach(report => {
                                if (report.type === 'remote-inbound-rtp' || report.type === 'inbound-rtp') {
                                    const lost = report.packetsLost || 0;
                                    const total = (report.packetsReceived || 0) + lost;
                                    const rtt = (report.roundTripTime || 0) * 1000; // convert seconds to ms
                                    if (total > 50) {
                                        sampled = true;
                                        worstLoss = Math.max(worstLoss, lost / total);
                                        worstRtt = Math.max(worstRtt, rtt);
                                    }
                                }
                            });
                        } catch (e) { }
                    }
                    for (const [viewerId, info] of listenerRegistry) {
                        if (info.netStats) {
                            sampled = true;
                            worstLoss = Math.max(worstLoss, info.netStats.burstLossRate || info.netStats.lossRate || 0);
                            worstRtt = Math.max(worstRtt, info.netStats.rtt || 0);
                        }
                        const dc = dataChannels.get(viewerId);
                        if (dc) maxBuffered = Math.max(maxBuffered, dc.bufferedAmount || 0);
                    }
                    if (sampled) {
                        const cur = currentFormatElem.value;
                        const curRank = LADDER.indexOf(cur);
                        const ceilingRank = LADDER.indexOf(window._preferredFormat || 'float32');
                        const st = document.getElementById('statusText');
                        const qb = document.getElementById('qosBadge');
                        const totalPeers = Math.max(peerConnections.size, listenerRegistry.size);
                        const congested = (worstLoss > 0.05 || worstRtt > 160 || maxBuffered > 131072);
                        const mildJitter = totalPeers > 2 && (worstLoss > 0.025 || worstRtt > 110 || maxBuffered > 65536);

                        if (congested && curRank > 0) {
                            qosProfileState.consecutiveBadTicks++;
                            qosProfileState.consecutiveCleanTicks = 0;
                            if (qosProfileState.consecutiveBadTicks >= 5 && (performance.now() - qosProfileState.lastAdjustmentTime > 5000)) {
                                qosProfileState.lastAdjustmentTime = performance.now();
                                qosProfileState.consecutiveBadTicks = 0;
                                const next = (worstLoss > 0.08 || worstRtt > 220) ? 'int16' : LADDER[curRank - 1];
                                currentFormatElem.value = next;
                                qosProfileState.currentMode = next;
                                extractorNode?.port.postMessage({ mode: next });
                                extractorNode?.port.postMessage({ command: 'network-stats', stats: { burstLossRate: worstLoss, jitter: worstRtt / 2 } });
                                if (st) st.textContent = ` AUTO-QOS: STEPPED DOWN TO ${next.toUpperCase()}`;
                                if (qb) qb.textContent = `AUTO-QOS (${next.toUpperCase()})`;
                            }
                        } else if (mildJitter && curRank > 0) {
                            qosProfileState.consecutiveBadTicks++;
                            qosProfileState.consecutiveCleanTicks = 0;
                            if (qosProfileState.consecutiveBadTicks >= 6 && (performance.now() - qosProfileState.lastAdjustmentTime > 6000)) {
                                qosProfileState.lastAdjustmentTime = performance.now();
                                qosProfileState.consecutiveBadTicks = 0;
                                const next = LADDER[curRank - 1];
                                currentFormatElem.value = next;
                                qosProfileState.currentMode = next;
                                extractorNode?.port.postMessage({ mode: next });
                                if (st) st.textContent = ` AUTO-QOS: STEPPED DOWN TO ${next.toUpperCase()}`;
                                if (qb) qb.textContent = `AUTO-QOS (${next.toUpperCase()})`;
                            }
                        } else if (!mildJitter && curRank < ceilingRank) {
                            qosProfileState.consecutiveCleanTicks++;
                            qosProfileState.consecutiveBadTicks = 0;
                            if (qosProfileState.consecutiveCleanTicks >= 12 && (performance.now() - qosProfileState.lastAdjustmentTime > 12000)) {
                                qosProfileState.lastAdjustmentTime = performance.now();
                                qosProfileState.consecutiveCleanTicks = 0;
                                const next = LADDER[curRank + 1];
                                currentFormatElem.value = next;
                                qosProfileState.currentMode = next;
                                extractorNode?.port.postMessage({ mode: next });
                                if (st) st.textContent = ` AUTO-QOS: RECOVERED TO ${next.toUpperCase()}`;
                                if (qb) qb.textContent = `AUTO-QOS (${next.toUpperCase()})`;
                            }
                        } else {
                            qosProfileState.consecutiveBadTicks = 0;
                        }
                    }
                }
                statsInterval = setTimeout(runTelemetryTick, tickMs);
            };
            statsInterval = setTimeout(runTelemetryTick, 1000);
        }
        function stopTelemetry() { if (statsInterval) clearTimeout(statsInterval); statsInterval = null; }

        function calculateRMS(timeData) {
            let sum = 0;
            for (let i = 0; i < timeData.length; i++) { const v = (timeData[i] - 128) / 128.0; sum += v * v; }
            return Math.sqrt(sum / timeData.length);
        }
        function calculatePeak(timeData) {
            let max = 0;
            for (let i = 0; i < timeData.length; i++) {
                const v = Math.abs((timeData[i] - 128) / 128.0);
                if (v > max) max = v;
            }
            return max;
        }

        let wavePhase = 0;
        let isVisualizerActive = false;

        // P2: Cache VU meter DOM references outside draw loop
        const _vuBarLeft = document.getElementById('vuBarLeft');
        const _vuBarRight = document.getElementById('vuBarRight');
        const _vuTextLeft = document.getElementById('vuTextLeft');
        const _vuTextRight = document.getElementById('vuTextRight');
        const _metricPeak = document.getElementById('metricPeak');
        const _metricLufs = document.getElementById('metricLufs');
        const _vuClipLeft = document.getElementById('vuClipLeft');
        const _vuClipRight = document.getElementById('vuClipRight');

        document.addEventListener('visibilitychange', () => {
            if (!isStreaming) return;
            if (document.hidden) {
                if (animFrameId) { clearTimeout(animFrameId); cancelAnimationFrame(animFrameId); animFrameId = null; }
            } else if (isVisualizerActive && !animFrameId) {
                startVisualizer();
            }
        });

        function startVisualizer() {
            isVisualizerActive = true;
            if (animFrameId) { clearTimeout(animFrameId); cancelAnimationFrame(animFrameId); }
            const bufferLength = analyserLeft ? analyserLeft.fftSize : 2048;
            const dataLeft = new Uint8Array(bufferLength);
            const dataRight = new Uint8Array(bufferLength);

            // Phase 1 (2.1): OffscreenCanvas & Web Worker offload
            if (!window._visWorker && typeof OffscreenCanvas !== 'undefined' && canvas.transferControlToOffscreen && !window._visOffscreenTransferred) {
                try {
                    window._visWorker = new VisualizerWorker();
                    const offscreen = canvas.transferControlToOffscreen();
                    window._visWorker.postMessage({ command: 'init', offscreenCanvas: offscreen }, [offscreen]);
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

            let lastDraw = 0;
            function draw(timestamp) {
                if (!isVisualizerActive) {
                    animFrameId = null;
                    return;
                }
                if (document.hidden || document.visibilityState !== 'visible') {
                    animFrameId = setTimeout(draw, 500);
                    return;
                }
                animFrameId = requestAnimationFrame(draw);
                if (timestamp - lastDraw < 33) return;
                lastDraw = timestamp;

                let rmsL = 0, rmsR = 0, peakL = 0, peakR = 0;
                const nativeFresh = activeNativeSession?.active
                    && (Date.now() - nativeMeterState.updatedAt < 450);
                if (analyserLeft && analyserRight && isStreaming && isVisualizerActive && !document.hidden) {
                    analyserLeft.getByteTimeDomainData(dataLeft);
                    analyserRight.getByteTimeDomainData(dataRight);
                    rmsL = calculateRMS(dataLeft);
                    rmsR = calculateRMS(dataRight);
                    peakL = calculatePeak(dataLeft);
                    peakR = calculatePeak(dataRight);
                } else if (nativeFresh && isStreaming) {
                    rmsL = nativeMeterState.rmsL;
                    rmsR = nativeMeterState.rmsR;
                    peakL = nativeMeterState.peakL;
                    peakR = nativeMeterState.peakR;
                    const srcLen = nativeMeterState.waveL.length || 64;
                    for (let i = 0; i < bufferLength; i++) {
                        const idx = (i * srcLen) / bufferLength;
                        const sL = nativeMeterState.waveL[Math.floor(idx) % srcLen] || 0;
                        const sR = nativeMeterState.waveR[Math.floor(idx) % srcLen] || 0;
                        dataLeft[i] = Math.max(0, Math.min(255, Math.round(128 + sL * 127)));
                        dataRight[i] = Math.max(0, Math.min(255, Math.round(128 + sR * 127)));
                    }
                }

                const dbL = rmsL > 0.0001 ? Math.round(20 * Math.log10(rmsL)) : -100;
                const dbR = rmsR > 0.0001 ? Math.round(20 * Math.log10(rmsR)) : -100;
                const maxPeak = Math.max(peakL, peakR);
                const peakDb = maxPeak > 0.0001 ? Math.round(20 * Math.log10(maxPeak) * 10) / 10 : -100;
                const maxRms = Math.max(rmsL, rmsR);
                const lufsEst = maxRms > 0.0001 ? Math.round((20 * Math.log10(maxRms) - 0.69) * 10) / 10 : -100;

                const pctL = Math.max(0, Math.min(100, (dbL + 60) * (100 / 60)));
                const pctR = Math.max(0, Math.min(100, (dbR + 60) * (100 / 60)));
                if (_vuBarLeft) _vuBarLeft.style.width = `${pctL}%`;
                if (_vuBarRight) _vuBarRight.style.width = `${pctR}%`;
                if (_vuTextLeft) _vuTextLeft.textContent = dbL <= -90 ? '- dB' : `${dbL} dB`;
                if (_vuTextRight) _vuTextRight.textContent = dbR <= -90 ? '- dB' : `${dbR} dB`;
                if (_metricPeak) _metricPeak.textContent = peakDb <= -90 ? '- dBFS' : `${peakDb} dBFS`;
                if (_metricLufs) _metricLufs.textContent = lufsEst <= -90 ? '- LUFS' : `${lufsEst} LUFS`;
                if (_vuClipLeft) _vuClipLeft.style.display = (peakL >= 0.995 || dbL > -0.5) ? 'inline' : 'none';
                if (_vuClipRight) _vuClipRight.style.display = (peakR >= 0.995 || dbR > -0.5) ? 'inline' : 'none';

                if (window._visWorker) {
                    window._visWorker.postMessage({
                        command: 'update-data',
                        timeData: new Float32Array(dataLeft).map(v => (v - 128) / 128),
                        timeDataL: new Float32Array(dataLeft).map(v => (v - 128) / 128),
                        timeDataR: new Float32Array(dataRight).map(v => (v - 128) / 128),
                        freqData: dataRight,
                        isPlaying: isStreaming && rmsL > 0.003,
                        sampleRate: audioCtx ? audioCtx.sampleRate : 48000,
                        theme: document.documentElement.getAttribute('data-theme') || 'dark',
                        combo: 'aurora',
                        phaseCorrelation: 1.0,
                        lufsIntegrated: typeof lufsEst !== 'undefined' ? lufsEst : -24.0
                    });
                    return;
                }

                if (canvas.width !== canvas.clientWidth || canvas.height !== canvas.clientHeight) {
                    canvas.width = canvas.clientWidth || 800;
                    canvas.height = canvas.clientHeight || 220;
                }
                wavePhase += 0.04;

                if (!canvasCtx) {
                    canvasCtx = canvas.getContext('2d');
                }
                canvasCtx.fillStyle = document.documentElement.getAttribute('data-theme') === 'light' ? 'rgba(245,243,255,0.65)' : 'rgba(3,5,12,0.55)';
                canvasCtx.fillRect(0, 0, canvas.width, canvas.height);

                const cy = canvas.height / 2;
                const sliceWidth = canvas.width / bufferLength;

                if (rmsL <= 0.003 || !isStreaming || (!analyserLeft && !nativeFresh)) {
                    canvasCtx.lineWidth = 2.5;
                    canvasCtx.strokeStyle = '#6366f1';
                    canvasCtx.beginPath();
                    for (let x = 0; x < canvas.width; x += 8) {
                        const y = cy + Math.sin(x * 0.012 + wavePhase) * 16 + Math.sin(x * 0.025 - wavePhase * 0.8) * 8;
                        if (x === 0) canvasCtx.moveTo(x, y); else canvasCtx.lineTo(x, y);
                    }
                    canvasCtx.stroke();

                    canvasCtx.lineWidth = 2;
                    canvasCtx.strokeStyle = '#22d3ee';
                    canvasCtx.beginPath();
                    for (let x = 0; x < canvas.width; x += 8) {
                        const y = cy + Math.sin(x * 0.015 - wavePhase * 1.2) * 14 + Math.cos(x * 0.03 + wavePhase) * 6;
                        if (x === 0) canvasCtx.moveTo(x, y); else canvasCtx.lineTo(x, y);
                    }
                    canvasCtx.stroke();
                } else {
                    canvasCtx.lineWidth = 2.5;
                    canvasCtx.strokeStyle = '#6366f1';
                    canvasCtx.beginPath();
                    let x = 0;
                    for (let i = 0; i < bufferLength; i += 2) {
                        const v = dataLeft[i] / 128.0;
                        const y = v * cy;
                        if (i === 0) canvasCtx.moveTo(x, y);
                        else {
                            const prevX = x - sliceWidth * 2;
                            const prevY = (dataLeft[i - 2] / 128.0) * cy;
                            canvasCtx.quadraticCurveTo(prevX, prevY, (prevX + x) / 2, (prevY + y) / 2);
                        }
                        x += sliceWidth * 2;
                    }
                    canvasCtx.stroke();

                    canvasCtx.lineWidth = 2;
                    canvasCtx.strokeStyle = '#22d3ee';
                    canvasCtx.beginPath();
                    x = 0;
                    for (let i = 0; i < bufferLength; i += 2) {
                        const v = dataRight[i] / 128.0;
                        const y = v * cy;
                        if (i === 0) canvasCtx.moveTo(x, y);
                        else {
                            const prevX = x - sliceWidth * 2;
                            const prevY = (dataRight[i - 2] / 128.0) * cy;
                            canvasCtx.quadraticCurveTo(prevX, prevY, (prevX + x) / 2, (prevY + y) / 2);
                        }
                        x += sliceWidth * 2;
                    }
                    canvasCtx.stroke();
                }
            }
            draw();
        }

        function stopVisualizer() {
            isVisualizerActive = false;
            if (animFrameId) { clearTimeout(animFrameId); cancelAnimationFrame(animFrameId); animFrameId = null; }
            if (window._visWorker) window._visWorker.postMessage({ command: 'update-data', isPlaying: false });
        }
        startVisualizer();

        let _bcastVizMode = 'bars';
        function toggleBroadcasterVizMode(btn) {
            if (_bcastVizMode === 'bars') _bcastVizMode = 'waterfall';
            else if (_bcastVizMode === 'waterfall') _bcastVizMode = 'vectorscope';
            else _bcastVizMode = 'bars';
            const labels = { bars: ' Mode: Spectrum', waterfall: ' Mode: Waterfall', vectorscope: ' Mode: Vectorscope' };
            if (btn) btn.textContent = labels[_bcastVizMode] || ' Mode: Spectrum';
            if (window._visWorker) window._visWorker.postMessage({ command: 'set-mode', vizMode: _bcastVizMode });
        }

        var _allNetworkUrls = window._allNetworkUrls || []; // U2: track all URLs for copy-all

        async function fetchNetworkInfo() {
            try {
                const res = await fetch(`${serverBaseUrl}/api/network-info`);
                if (!res.ok) throw new Error(`HTTP ${res.status}`);
                const data = await res.json();
                networkInfoRetryCount = 0;
                if (networkRetryTimer) { clearTimeout(networkRetryTimer); networkRetryTimer = null; }
                const hub = document.getElementById('networkHubGrid');
                if (!hub) return;
                hub.innerHTML = '';
                if (!data || !data.interfaces || !Array.isArray(data.interfaces) || data.interfaces.length === 0) {
                    hub.innerHTML = '<div style="color:var(--amber);font-size:0.78rem;">Waiting for LAN / USB network interfaces...</div>';
                    _allNetworkUrls = [];
                    return;
                }
                _allNetworkUrls = data.interfaces.map(i => i.url || '');
                data.interfaces.forEach(iface => {
                    try {
                        const c = iface.color || '#6366f1';
                        const card = document.createElement('div');
                        card.className = 'hub-card';
                        card.style.borderColor = c + '33';
                        const pinParam = activeRoomPin ? '?pin=' + activeRoomPin : '';
                        const fullUrl = (iface.url || '') + pinParam;
                        const qrSrc = iface.qr && !activeRoomPin ? iface.qr : (`${serverBaseUrl}/api/qr?url=` + encodeURIComponent(fullUrl));
                        const safeUrl = fullUrl.replace(/'/g, '');
                        const isLoopback = /127\.0\.0\.1|localhost/i.test(fullUrl) || /local|loopback/i.test(iface.type || '');
                        const qrDisplay = isLoopback ? 'none' : 'block';
                        card.innerHTML = `
                            <div class="hub-card-type" style="color:${escapeHtml(c)};">${escapeHtml(iface.type)}</div>
                            <div class="hub-card-name">Adapter: ${escapeHtml(iface.name)}</div>
                            <div class="hub-url" onclick="copyUrl('${safeUrl}',this)" title="Click to Copy">${escapeHtml(fullUrl)}</div>
                            <div style="display:flex;gap:0.4rem;margin-top:0.3rem;">
                                <button class="hub-copy-btn" style="flex:1;" onclick="copyUrl('${safeUrl}', this)">Copy URL</button>
                                <button class="hub-copy-btn" style="flex:1;background:rgba(34,211,238,0.1);color:var(--teal);" onclick="toggleQr(this,'${safeUrl}')">QR Code</button>
                            </div>
                            <div class="qr-box" style="display:${qrDisplay};text-align:center;margin-top:0.55rem;padding:0.45rem;background:rgba(0,0,0,0.28);border-radius:8px;">
                                <canvas class="hub-qr-canvas" data-url="${escapeHtml(fullUrl)}" style="display:block;margin:0 auto;max-width:116px;max-height:116px;border-radius:6px;background:#fff;padding:4px;"></canvas>
                                <img class="hub-qr-img" src="${escapeHtml(qrSrc)}" alt="QR Code" style="display:none;margin:0 auto;max-width:116px;border-radius:6px;background:#fff;padding:4px;" />
                                <div style="font-size:0.65rem;color:var(--text2);margin-top:0.3rem;">Scan with camera on ${escapeHtml(iface.label || 'Mobile')}</div>
                            </div>
                        `;
                        hub.appendChild(card);
                    } catch (e) {
                        hub.innerHTML += '<div style="color:#f87171;font-size:0.78rem;">Adapter parse warning: ' + escapeHtml(String(e.message)) + '</div>';
                    }
                });

                // Populate main waiting area cleanly when zero listeners connected
                const waitingEl = document.getElementById('listenerMapWaiting');
                if (waitingEl && listenerRegistry.size === 0) {
                    const remoteIfaces = data.interfaces.filter(iface => !/127\.0\.0\.1|localhost/i.test(iface.url || ''));
                    const displayIfaces = remoteIfaces.length > 0 ? remoteIfaces : data.interfaces;
                    waitingEl.innerHTML = `
                        <div style="width:100%;text-align:center;margin-bottom:0.85rem;color:var(--text2);font-size:0.86rem;">
                            Ready for listeners. Scan a QR code or open the URL on your mobile device:
                        </div>
                        <div style="display:flex;flex-wrap:wrap;gap:0.85rem;justify-content:center;width:100%;">
                            ${displayIfaces.map(iface => {
                        const c = iface.color || '#6366f1';
                        const pinParam = activeRoomPin ? ('?pin=' + activeRoomPin) : '';
                        const fullUrl = iface.url + pinParam;
                        const qr = iface.qr && !activeRoomPin ? iface.qr : (`${serverBaseUrl}/api/qr?url=` + encodeURIComponent(fullUrl));
                        const sUrl = fullUrl.replace(/'/g, '');
                        return `
                                    <div style="background:var(--surface);border:1px solid ${escapeHtml(c)}44;border-radius:12px;padding:0.85rem;width:220px;text-align:center;box-shadow:0 4px 18px rgba(0,0,0,0.3);">
                                        <div style="color:${escapeHtml(c)};font-weight:700;font-size:0.84rem;margin-bottom:0.15rem;">${escapeHtml(iface.type)}</div>
                                        <div style="font-size:0.72rem;color:var(--text3);margin-bottom:0.5rem;">${escapeHtml(iface.name)}</div>
                                        <canvas class="hub-qr-canvas" data-url="${escapeHtml(fullUrl)}" style="width:130px;height:130px;border-radius:8px;background:#fff;padding:5px;margin:0 auto 0.5rem;display:block;"></canvas>
                                        <img src="${escapeHtml(qr)}" class="hub-qr-img" alt="QR Code" style="width:130px;height:130px;border-radius:8px;background:#fff;padding:5px;margin:0 auto 0.5rem;display:none;" />
                                        <div style="font-family:monospace;font-size:0.72rem;color:var(--teal);background:rgba(0,0,0,0.4);padding:0.35rem;border-radius:6px;word-break:break-all;cursor:pointer;margin-bottom:0.5rem;" onclick="copyUrl('${sUrl}',this)">${escapeHtml(fullUrl)}</div>
                                        <button style="width:100%;padding:0.4rem;border-radius:6px;border:none;background:${escapeHtml(c)};color:#fff;font-weight:600;font-size:0.78rem;cursor:pointer;" onclick="copyUrl('${sUrl}',this)">Copy ${escapeHtml(iface.label || 'URL')}</button>
                                    </div>
                                `;
                    }).join('')}
                        </div>
                    `;
                }

                // Render QR codes directly onto canvas elements via client-side generator, fallback to img if needed
                document.querySelectorAll('.hub-qr-canvas').forEach(cv => {
                    const url = (cv as HTMLElement).dataset.url;
                    if (window.QRCode && typeof window.QRCode.toCanvas === 'function') {
                        window.QRCode.toCanvas(cv, url, { width: 130, margin: 3, color: { dark: '#05070e', light: '#ffffff' } }, (err) => {
                            if (err) { (cv as HTMLElement).style.display = 'none'; const im = cv.nextElementSibling as HTMLElement | null; if (im) im.style.display = 'block'; }
                        });
                    } else {
                        (cv as HTMLElement).style.display = 'none'; const im = cv.nextElementSibling as HTMLElement | null; if (im) im.style.display = 'block';
                    }
                });
            } catch (e) {
                const hub = document.getElementById('networkHubGrid');
                networkInfoRetryCount++;
                if (networkInfoRetryCount <= 8) {
                    if (hub) hub.innerHTML = '<div style="color:var(--text2);font-size:0.78rem;">Starting local signaling hub…</div>';
                    const delay = Math.min(2500, 500 * networkInfoRetryCount);
                    if (!networkRetryTimer) {
                        networkRetryTimer = window.setTimeout(() => {
                            networkRetryTimer = null;
                            fetchNetworkInfo();
                        }, delay);
                    }
                } else {
                    if (hub) hub.innerHTML = '<div style="color:#f59e0b;font-size:0.78rem;">Signaling hub offline on port 3000. Check server status.</div>';
                }
            }
        }
        function copyUrl(url, el) {
            navigator.clipboard.writeText(url).catch(() => { });
            const orig = el.textContent;
            el.textContent = ' Copied!';
            setTimeout(() => el.textContent = orig, 2000);
        }
        // U2: Copy all network URLs to clipboard
        function copyAllUrls() {
            if (_allNetworkUrls.length === 0) return;
            navigator.clipboard.writeText(_allNetworkUrls.join('\n')).catch(() => { });
            const btn = document.getElementById('copyAllBtn');
            if (btn) { btn.textContent = ' All Copied!'; setTimeout(() => btn.textContent = ' Copy All URLs', 2000); }
        }
        // U6: Toggle QR code box visibility
        function toggleQr(btn, url) {
            const card = btn.closest('.hub-card');
            const box = card?.querySelector('.qr-box');
            if (!box) return;
            if (box.style.display === 'none') {
                box.style.display = 'block';
                btn.style.background = 'rgba(34,211,238,0.2)';
            } else {
                box.style.display = 'none';
            }
        }
        // Mobile tab switcher for Studio vs Network Hub (< 1150px)
        function switchMobView(view, btnEl) {
            const main = document.querySelector('.main-content');
            const right = document.querySelector('.right-panel');
            const studioBtn = document.getElementById('mobTabStudio');
            const hubBtn = document.getElementById('mobTabHub');
            if (studioBtn) { studioBtn.style.background = view === 'studio' ? 'var(--indigo)' : 'transparent'; studioBtn.style.color = view === 'studio' ? '#fff' : 'var(--text2)'; }
            if (hubBtn) { hubBtn.style.background = view === 'hub' ? 'var(--teal)' : 'transparent'; hubBtn.style.color = view === 'hub' ? '#fff' : 'var(--text2)'; }
            if (view === 'hub') {
                if (main) main.classList.add('mob-hidden');
                if (right) right.classList.add('mob-active');
            } else {
                if (main) main.classList.remove('mob-hidden');
                if (right) right.classList.remove('mob-active');
            }
        }
        // U1: Filter listener cards by IP text
        function filterChannels(query) {
            const q = (query || '').toLowerCase();
            document.querySelectorAll('#listenerMap > div[id^="listener-"]').forEach(card => {
                const text = card.textContent.toLowerCase();
                card.style.display = (!q || text.includes(q)) ? '' : 'none';
            });
        }
        fetchNetworkInfo();
        // P3: Throttle to 10s  adapters rarely change
        setInterval(fetchNetworkInfo, 10000);

        //  Theme 
        function toggleTheme() {
            const cur = document.documentElement.getAttribute('data-theme') || 'dark';
            const next = cur === 'dark' ? 'light' : 'dark';
            document.documentElement.setAttribute('data-theme', next);
            localStorage.setItem('hifi-theme', next);
            updateThemeUI(next);
        }
        function updateThemeUI(t) {
            ['themeIcon', 'barThemeIcon'].forEach(id => { const el = document.getElementById(id); if (el) el.textContent = t === 'light' ? '' : ''; });
            const tEl = document.getElementById('themeText'); if (tEl) tEl.textContent = t === 'light' ? 'Light Mode' : 'Dark Mode';
            const bEl = document.getElementById('barThemeText'); if (bEl) bEl.textContent = t === 'light' ? 'Light' : 'Dark';
        }
        let daemonWs = null;
        function toggleNativeDaemonConnection() {
            const btn = document.getElementById('daemonConnectBtn');
            const badge = document.getElementById('daemonStatusBadge');
            if (daemonWs && (daemonWs.readyState === WebSocket.OPEN || daemonWs.readyState === WebSocket.CONNECTING)) {
                daemonWs.close();
                daemonWs = null;
                if (badge) { badge.textContent = 'Native Daemon: Off'; badge.style.color = 'var(--text2)'; }
                if (btn) btn.textContent = ' WASAPI Daemon';
                logEvent('INFO', 'Disconnected from Native WASAPI Audio Daemon.');
                return;
            }
            try {
                if (badge) { badge.textContent = 'Native Daemon: Connecting...'; badge.style.color = 'var(--amber)'; }
                daemonWs = new WebSocket('ws://127.0.0.1:3001');
                daemonWs.binaryType = 'arraybuffer';
                daemonWs.onopen = () => {
                    if (badge) { badge.textContent = ' WASAPI Native Daemon Connected'; badge.style.color = 'var(--green)'; }
                    if (btn) btn.textContent = ' Disconnect Daemon';
                    logEvent('INFO', 'Connected to Native WASAPI Companion Daemon (ws://127.0.0.1:3001). Zero-latency system audio active.');
                    daemonWs.send(JSON.stringify({ command: 'start_capture' }));
                };
                daemonWs.onmessage = (event) => {
                    if (event.data && extractorNode && extractorNode.port) {
                        extractorNode.port.postMessage({ command: 'inject-pcm', buffer: event.data });
                    }
                };
                daemonWs.onerror = () => {
                    if (badge) { badge.textContent = 'Daemon Error / Not Running'; badge.style.color = '#ef4444'; }
                    if (btn) btn.textContent = ' Retry WASAPI Daemon';
                    logEvent('WARN', 'Native Daemon connection error. Ensure hifi-streamer-daemon is running.');
                };
                daemonWs.onclose = () => {
                    if (badge) { badge.textContent = 'Native Daemon: Offline'; badge.style.color = 'var(--text2)'; }
                    if (btn) btn.textContent = ' WASAPI Daemon';
                };
            } catch (e) {
                if (badge) { badge.textContent = 'Daemon Failed'; badge.style.color = '#ef4444'; }
            }
        }

        //  Mobile sidebar 
        function openSidebar() { document.getElementById('sidebar').classList.add('open'); document.getElementById('sidebarOverlay').classList.add('show'); }
        function closeSidebar() { document.getElementById('sidebar').classList.remove('open'); document.getElementById('sidebarOverlay').classList.remove('show'); }




        function applyNativeAudioUiState(state: { active: boolean; pin: string; format: string; transport: string }) {
            const startBtn = document.getElementById('startBtn') as HTMLButtonElement | null;
            const stopBtn = document.getElementById('stopBtn') as HTMLButtonElement | null;
            const ring = document.getElementById('statusRing');
            const st = document.getElementById('statusText');
            const pinInput = document.getElementById('customPinInput') as HTMLInputElement | null;
            const pinWrap = document.getElementById('pinBadgeWrap');
            const pinTxt = document.getElementById('activePinText');
            const fmtSel = document.getElementById('audioFormat') as HTMLSelectElement | null;
            const bypass = document.getElementById('nativeDesktopBypass') as HTMLInputElement | null;

            if (state && state.active) {
                activeNativeSession = state;
                isStreaming = true;
                if (bypass) {
                    bypass.checked = true;
                    updateBypassHelperText(true);
                }
                if (state.pin) {
                    activeRoomPin = state.pin;
                    if (pinInput) pinInput.value = state.pin;
                    if (pinWrap && pinTxt) {
                        pinTxt.textContent = state.pin;
                        pinWrap.style.display = 'flex';
                    }
                    if (socket && socket.connected) {
                        socket.emit('join-broadcaster', { pin: state.pin });
                    }
                }
                syncPresetAndPipelineUi(state.format || 'auto', true);
                const mf = document.getElementById('metricFormat');
                if (mf && !nativeLiveTelemetry) {
                    const initialLabel = (state.format || 'auto') === 'auto'
                        ? `24-Bit PCM · ${Math.round(lastLiveSampleRateHz / 1000)} kHz`
                        : `${String(state.format).toUpperCase()} · ${Math.round(lastLiveSampleRateHz / 1000)} kHz`;
                    mf.textContent = initialLabel;
                    mf.style.color = 'var(--teal)';
                }
                if (startBtn) startBtn.style.display = 'none';
                if (stopBtn) stopBtn.style.display = 'flex';
                if (ring) ring.classList.add('live');
                if (st && (st.textContent === 'Studio Offline' || st.textContent === 'Ready')) {
                    st.textContent = 'Connecting to receiver…';
                }
                if (!nativePollInterval) {
                    nativePollInterval = window.setInterval(updateListenersMetric, 2000);
                }
                updateListenersMetric();
                fetchNetworkInfo();
            } else {
                activeNativeSession = null;
                nativeLiveTelemetry = null;
                nativeMeterState.updatedAt = 0;
                isStreaming = false;
                if (nativePollInterval) {
                    clearInterval(nativePollInterval);
                    nativePollInterval = null;
                }
                for (const [k, v] of Array.from(listenerRegistry.entries())) {
                    if (v?.sessionId === 'native-udp') listenerRegistry.delete(k);
                }
                lastApiListenerCount = 0;
                renderListenerMap();
                const mf = document.getElementById('metricFormat');
                if (mf) {
                    mf.textContent = 'Auto Ready';
                    mf.style.color = '';
                }
                if (startBtn) {
                    startBtn.style.display = 'flex';
                    startBtn.innerHTML = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polygon points="5 3 19 12 5 21 5 3"></polygon></svg> Start Broadcast';
                    startBtn.style.background = '';
                    startBtn.disabled = false;
                }
                if (stopBtn) stopBtn.style.display = 'none';
                if (ring) {
                    ring.classList.remove('live');
                    ring.style.background = '';
                }
                if (st) st.textContent = 'Ready';
                const mb = document.getElementById('metricBitrate');
                const bb = document.getElementById('barBitrate');
                if (mb) mb.textContent = '0 kbps';
                if (bb) bb.textContent = '0 kbps';
            }
        }

// --- Tauri Native Telemetry & Meter Listeners ---
        if (typeof window !== 'undefined' && (window as any).__TAURI__ && (window as any).__TAURI__.event) {
            (window as any).__TAURI__.event.listen('live-sample-rate', (event: any) => {
                const liveRate = Number(event.payload) || 48000;
                lastLiveSampleRateHz = liveRate;
                const metricFormat = document.getElementById('metricFormat');
                if (metricFormat && !nativeLiveTelemetry) {
                    const fmt = activeNativeSession?.format || 'auto';
                    metricFormat.textContent = fmt === 'auto'
                        ? `24-Bit PCM · ${Math.round(liveRate / 1000)} kHz`
                        : `${fmt.toUpperCase()} · ${Math.round(liveRate / 1000)} kHz`;
                    metricFormat.style.color = 'var(--teal)';
                }
            });

            (window as any).__TAURI__.event.listen('live-stream-telemetry', (event: any) => {
                const p = event?.payload;
                if (!p) return;
                nativeLiveTelemetry = p;
                lastLiveSampleRateHz = Number(p.sampleRateHz) || 48000;
                const metricFormat = document.getElementById('metricFormat');
                if (metricFormat) {
                    metricFormat.textContent = p.formatLabel || `${p.format} · ${Math.round(lastLiveSampleRateHz / 1000)} kHz`;
                    metricFormat.style.color = p.format === 'opus' ? '#38bdf8' : 'var(--teal)';
                }
                const hasPeers = Math.max(listenerRegistry.size, lastApiListenerCount, Number(p.activeReceivers) || 0) > 0;
                const kbps = hasPeers && p.bitrateKbps ? `${p.bitrateKbps} kbps` : '0 kbps';
                const mb = document.getElementById('metricBitrate');
                const bb = document.getElementById('barBitrate');
                if (mb) mb.textContent = kbps;
                if (bb) bb.textContent = kbps;
                syncPresetAndPipelineUi(activeNativeSession?.format || p.format || 'auto', true, p.formatLabel);
            });

            (window as any).__TAURI__.event.listen('native-audio-meters', (event: any) => {
                const m = event?.payload;
                if (!m) return;
                nativeMeterState.rmsL = Number(m.rmsL) || 0;
                nativeMeterState.rmsR = Number(m.rmsR) || 0;
                nativeMeterState.peakL = Number(m.peakL) || 0;
                nativeMeterState.peakR = Number(m.peakR) || 0;
                if (Array.isArray(m.waveL)) {
                    for (let i = 0; i < Math.min(64, m.waveL.length); i++) {
                        nativeMeterState.waveL[i] = Number(m.waveL[i]) || 0;
                    }
                }
                if (Array.isArray(m.waveR)) {
                    for (let i = 0; i < Math.min(64, m.waveR.length); i++) {
                        nativeMeterState.waveR[i] = Number(m.waveR[i]) || 0;
                    }
                }
                nativeMeterState.updatedAt = Date.now();
            });

            (window as any).__TAURI__.event.listen('native-audio-state', (event: any) => {
                if (event && event.payload) {
                    applyNativeAudioUiState(event.payload);
                }
            });

            if (typeof invoke === 'function') {
                invoke('get_native_audio_state')
                    .then((state: any) => {
                        if (state && state.active) {
                            applyNativeAudioUiState(state);
                        }
                    })
                    .catch(() => {});
            }

            /**
             * C2/M6. `statusText` used to read "BROADCASTING LIVE" from the moment the
             * capture thread started, whether or not anything was receiving — which is
             * precisely the measured cold-start case, where a 2 s stream produced zero
             * received packets while the phone's Wi-Fi radio was still in power-save.
             * The sender now says "Connecting" until a receiver has actually answered a
             * ping, and says so again if every receiver stops answering.
             *
             * This tracks the *direct UDP* fan-out only. Browser viewers arrive through
             * `hifi-server` and are counted by `metricListeners`; conflating the two is
             * how U1's fabricated numbers happened, so they stay separate.
             */
            (window as any).__TAURI__.event.listen('stream-link-state', (event: any) => {
                const { state, receivers } = event.payload || {};
                const st = document.getElementById('statusText');
                const ring = document.getElementById('statusRing');
                if (!st) return;
                const total = Math.max(Number(receivers) || 0, lastApiListenerCount, listenerRegistry.size);
                if (state === 'streaming') {
                    smoothedLinkNonStreamingCount = 0;
                    st.textContent = total === 1
                        ? 'BROADCASTING LIVE — 1 receiver'
                        : `BROADCASTING LIVE — ${total} receivers`;
                    if (ring) ring.style.background = 'var(--teal)';
                } else if (state === 'stalled') {
                    if (lastApiListenerCount > 0) return;
                    smoothedLinkNonStreamingCount++;
                    if (smoothedLinkNonStreamingCount < 2) return;
                    st.textContent = 'No receiver responding';
                    if (ring) ring.style.background = '#ef4444';
                    logEvent('WARN', 'Every receiver stopped answering keepalives; audio is going nowhere.');
                } else {
                    if (lastApiListenerCount > 0) return;
                    smoothedLinkNonStreamingCount++;
                    if (smoothedLinkNonStreamingCount < 2 && st.textContent?.startsWith('BROADCASTING LIVE')) return;
                    st.textContent = 'Connecting to receiver…';
                    if (ring) ring.style.background = '#f59e0b';
                }
            });
        }

// Expose for HTML onclick handlers
window.copyUrl = copyUrl;
window.copyAllUrls = copyAllUrls;
window.toggleQr = toggleQr;
window.switchMobView = switchMobView;
window.filterChannels = filterChannels;
window.toggleTheme = toggleTheme;
window.toggleNativeDaemonConnection = toggleNativeDaemonConnection;
window.openSidebar = openSidebar;
window.closeSidebar = closeSidebar;
window.switchNavTab = typeof switchNavTab !== 'undefined' ? switchNavTab : null;
window.applyDspPreset = typeof applyDspPreset !== 'undefined' ? applyDspPreset : null;
window.copyPin = typeof copyPin !== 'undefined' ? copyPin : null;
window.stopBroadcast = typeof stopBroadcast !== 'undefined' ? stopBroadcast : null;
window.startBroadcast = typeof startBroadcast !== 'undefined' ? startBroadcast : null;
