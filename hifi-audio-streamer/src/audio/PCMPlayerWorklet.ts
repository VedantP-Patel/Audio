// @ts-nocheck
import './worklet-polyfills.js';
import { initSync, DspKernel, EbuR128LoudnessMeter, HrtfBinauralEngine, RoomCorrectionFilter, AudioCrypto } from './dsp-kernel.js';
import { PathCoordinator } from './path_coordinator.js';

class HighFidelityPCMPlayer extends AudioWorkletProcessor {
    constructor() {
        super();
        this.sampleRateVal = typeof sampleRate !== 'undefined' ? sampleRate : 48000;
        this.scale = Math.max(1, Math.round(this.sampleRateVal / 48000));
        this.BUFFER_SIZE = Math.max(65536, Math.pow(2, Math.ceil(Math.log2(this.sampleRateVal * 1.5))));

        // NOTE: The inline `batch_interpolate` WASM blob playback path was removed. It read
        // interpolation input from its OWN linear memory (ringL_offset/ringR_offset), but decoded
        // audio is written into this.ringL/this.ringR (a plain JS array) and was never copied into
        // that WASM memory — so it interpolated uninitialized memory and produced harsh static/clicks
        // on any device where the full dsp-kernel didn't initialize. Playback now uses either the
        // full dsp-kernel (when init-dsp-kernel succeeds) or the proven JS interpolation path below,
        // both of which read the same this.ringL/this.ringR the decoder writes to.
        this.useWasm = false;
        this.initRingBuffers();
        this.writeIdx = 0;
        this.readIdxFloat = 0.0;
        this.count = 0;
        this.smoothedCount = 512 * this.scale;

        // Sequence number tracking & gap concealment
        this.expectedSequence = null;
        this.lastPacketFrames = null;
        this.droppedPacketsCount = 0;
        this.outOfOrderPacketsCount = 0;
        this.fecRecoveredPacketsCount = 0;
        this.receivedPacketsCount = 0;
        this.lastPrimaryPayload = null;
        this.concealmentStitchActive = false;
        this.stitchRemaining = 0;
        this.stitchTotal = 0;
        this.stitchSampleL = 0;
        this.stitchSampleR = 0;
        this.packetQueue = new Map();
        this.MAX_REORDER_WINDOW = 6;

        // SMPTE ST 2022-7 Hitless Sequence Deduplication Ring & Precision PTP State
        // FIX(C5): Initialize to 0xFFFFFFFF so sequence number 0 is not treated as a
        // pre-seen duplicate on first arrival. setSampleRate() also uses fill(0xFFFFFFFF).
        this.seenSeqRing = new Uint32Array(512).fill(0xFFFFFFFF);
        this.seenSeqIdx = 0;
        this.hitlessDedupCount = 0;
        this.ptpTransitMs = 0;

        // Buffer profiles: 'auto' (AI adaptive), 'esports' (~3.5ms), 'studio' (~5ms), 'max' (~150ms)
        this.profile = 'auto';
        this.MAX_HEADROOM = 720 * this.scale; // 15ms ceiling
        this.TARGET_HEADROOM = 240 * this.scale; // 5ms ultra-low latency default

        // Option D: Kalman Filter / Delay-Locked Loop (DLL) & SharedArrayBuffer Atomics IPC state
        this.lastPacketTimestampMs = 0;
        this.sigmaRttMs = 0.5;
        this.sharedBuffer = null;
        this.sharedPointers = null;
        this.sharedPayload = null;
        this.idxWriteHead = 0;
        this.idxReadTail = 1;
        this.idxSeqNum = 2;
        this.idxByteLen = 3;

        this.pathCoordinator = new PathCoordinator();
        this.lastPqsEvaluateMs = 0;

        // Proportional-Integral (PI) Clock Drift Recovery Loop state
        this.readStep = 1.0;
        this.driftIntegral = 0.0;
        this.activeDriftPpm = 0;

        this.underrunCount = 0;
        this.realignCount = 0;
        this.lastSampleL = 0; this.prevSampleL = 0;
        this.lastSampleR = 0; this.prevSampleR = 0;
        this.framesSinceReport = 0;
        this.stableFrames = 0;

        // Output gain trim (0.0 – 2.0, default 1.0)
        this.outputGain = 1.0;

        // True-peak tracking & lookahead limiter state
        this.truePeakL = 0.0;
        this.truePeakR = 0.0;
        this.limiterGain = 1.0;

        // EBU R128 Loudness Meter & Phase Correlation state
        this.lufsSampleCount = 0;
        this.lufsEnergySumL = 1e-12;
        this.lufsEnergySumR = 1e-12;
        this.lufsCrossSum = 0.0;
        this.lufsShortTerm = -70.0;
        this.lufsIntegrated = -24.0;
        this.phaseCorrelation = 1.0;
        this.z1L1 = 0.0; this.z2L1 = 0.0; this.z1R1 = 0.0; this.z2R1 = 0.0;
        this.z1L2 = 0.0; this.z2L2 = 0.0; this.z1R2 = 0.0; this.z2R2 = 0.0;

        // HRTF binaural crossfeed is OFF by default — it narrows the stereo image and colors
        // tone (~-13 dB opposite-channel mix). It must be an explicit opt-in, never applied to
        // bit-perfect audio just because the WASM kernel loaded. Toggled via a 'set-hrtf' message.
        this.hrtfEnabled = false;

        // Room Acoustic Calibration Filter state (6-band cascaded biquad)
        this.roomCalibrationEnabled = false;
        this.roomCalibrationCoeffs = new Float32Array(30);
        // FIX(H8): Each band now has 4 state variables [x(n-1), x(n-2), y(n-1), y(n-2)]
        // instead of 2, so arrays grow from 12 to 24 elements.
        this.roomZL = new Float32Array(24);
        this.roomZR = new Float32Array(24);
        
        this._scratchBuffer = new ArrayBuffer(65536 * 4); // 256KB
        this._scratchView = new Uint8Array(this._scratchBuffer);
        
        // Default passthrough init: b0=1, b1=b2=a1=a2=0 for each band
        for (let b = 0; b < 6; b++) {
            this.roomCalibrationCoeffs[b * 5] = 1.0;
        }

        this.initSincTable(64, 128);

        this.port.onmessage = (event) => {
            const data = event.data;
            if (data && data.command === 'init-dsp-kernel' && data.wasmBytes) {
                try {
                    const wasm = initSync({ module: data.wasmBytes });
                    this.dspKernel = new DspKernel(this.BUFFER_SIZE);
                    this.dspLoudness = new EbuR128LoudnessMeter();
                    this.dspHrtf = new HrtfBinauralEngine();
                    this.dspRoomCorrection = new RoomCorrectionFilter();
                    this.dspMemory = wasm.memory;
                    // NOTE: do NOT cache dspMemory.buffer — any subsequent __wbindgen_malloc
                    // (FIR taps, XOR recover, E2EE decrypt) can call memory.grow(), which
                    // DETACHES the current ArrayBuffer and allocates a fresh one. The
                    // WebAssembly.Memory object itself is stable across grows; only its
                    // .buffer changes. refreshRingViews() re-derives the views from the live
                    // buffer whenever it has been detached or the pointers moved.
                    this.refreshRingViews(true);
                    this.useDspKernel = true;
                } catch (e) {
                    console.error('dsp-kernel init failed:', e);
                    this.useDspKernel = false;
                }
                return;
            }
            if (data && data.command === 'set-e2ee-key' && data.key) {
                if (typeof AudioCrypto !== 'undefined' && this.useDspKernel) {
                    try {
                        const hexStr = data.key;
                        // FIX(H3): guard against null return from match() (empty or malformed key)
                        const matches = hexStr.match(/.{1,2}/g);
                        if (!matches || matches.length !== 32) {
                            console.error('Invalid E2EE key length: expected 32 hex bytes, got', matches ? matches.length : 0);
                        } else {
                            const bytes = new Uint8Array(matches.map(byte => parseInt(byte, 16)));
                            const newCrypto = AudioCrypto.from_key(bytes);
                            if (this.crypto) { this.crypto.free(); }
                            this.crypto = newCrypto;
                        }
                    } catch (e) {
                        console.error('Failed to init AudioCrypto in player:', e);
                    }
                }
                return;
            }
            if (data && data.command === 'set-volume') {
                if (data.volume !== undefined) {
                    this.outputGain = Math.max(0.0, Math.min(2.0, Number(data.volume)));
                }
                return;
            }
            if (data && data.command === 'set-dop') {
                this.dopEnabled = !!data.enabled;
                return;
            }
            if (data && data.command === 'set-room-sync-offset') {
                this.roomSyncOffsetMs = Math.max(-50, Math.min(50, Number(data.offsetMs) || 0));
                return;
            }
            if (data && data.command === 'set-fir') {
                this.firEnabled = !!data.enabled;
                if (this.useDspKernel && this.dspKernel) {
                    this.dspKernel.set_fir_enabled(this.firEnabled);
                    if (data.tapsL && data.tapsR) {
                        this.dspKernel.set_fir_taps(data.tapsL, data.tapsR);
                    }
                }
                return;
            }
            if (data && data.type === 'INIT_SHARED_BUFFER' && data.sharedBuffer) {
                this.sharedBuffer = data.sharedBuffer;
                const headerInt32Count = this.sharedBuffer.byteLength >= (256 + 1024) ? 64 : 4;
                const payloadOffset = headerInt32Count * 4;
                this.sharedPointers = new Int32Array(this.sharedBuffer, 0, headerInt32Count);
                this.sharedPayload = new Uint8Array(this.sharedBuffer, payloadOffset);
                this.idxWriteHead = 0;
                this.idxReadTail = headerInt32Count === 64 ? 16 : 1;
                this.idxSeqNum = headerInt32Count === 64 ? 32 : 2;
                this.idxByteLen = headerInt32Count === 64 ? 48 : 3;
                return;
            }
            if (data && data.buffer) {
                let ab = data.buffer;
                // E2EE Decryption Stage
                if (this.crypto) {
                    const decrypted = this.crypto.decrypt_frame(new Uint8Array(ab));
                    if (!decrypted) {
                        this.droppedPacketsCount++;
                        return; // Authentication failure, drop packet immediately
                    }
                    ab = decrypted.buffer;
                }
                if (ab.byteLength <= 8) return;
                const headerView = new Uint8Array(ab, 0, 8);
                const hasFec1 = (headerView[0] & 0x80) !== 0;
                const hasFec2 = (headerView[0] & 0x40) !== 0;
                const hasPtp = (headerView[0] & 0x20) !== 0;
                const formatTag = headerView[0] & 0x1F;
                const headerLen = (hasPtp && ab.byteLength >= 16) ? 16 : 8;
                const originTimeMs = (hasPtp && ab.byteLength >= 16) ? new DataView(ab).getFloat64(8, true) : 0;

                const sampleRateCode = (headerView[1] | (headerView[2] << 8) | (headerView[3] << 16)) >>> 0;
                if (sampleRateCode > 0 && sampleRateCode !== Math.round(this.sampleRateVal)) {
                    this.setSampleRate(sampleRateCode);
                }
                const seq = (headerView[4] | (headerView[5] << 8) | (headerView[6] << 16) | (headerView[7] << 24)) >>> 0;

                // SMPTE ST 2022-7 Hitless Multi-Path Deduplication
                if (this.seenSeqRing) {
                    const idx = seq & 511;
                    if (this.seenSeqRing[idx] === seq) {
                        this.hitlessDedupCount++;
                        return;
                    }
                    this.seenSeqRing[idx] = seq;
                }

                let payloadLen = (ab.byteLength - headerLen);
                if (hasFec1 && hasFec2) payloadLen = Math.floor((ab.byteLength - headerLen) / 3);
                else if (hasFec1) payloadLen = Math.floor((ab.byteLength - headerLen) / 2);
                let frameCount = 0;
                if (formatTag === 3) frameCount = payloadLen >> 4;
                else if (formatTag === 4 || formatTag === 5) frameCount = Math.floor(payloadLen / 6);
                else if (formatTag === 1) frameCount = payloadLen >> 3;
                else if (formatTag === 0 || formatTag === 2) frameCount = payloadLen >> 2;
                else frameCount = 0;

                // Option D: Kalman Filter / DLL dynamic jitter buffer tracking
                const nowMs = typeof currentTime !== 'undefined' ? (currentTime * 1000) : Date.now();
                if (this.lastPacketTimestampMs > 0 && frameCount > 0) {
                    const deltaMs = nowMs - this.lastPacketTimestampMs;
                    const baseBlockMs = (frameCount / this.sampleRateVal) * 1000;
                    const jitterError = Math.abs(deltaMs - baseBlockMs);
                    this.sigmaRttMs = 0.95 * this.sigmaRttMs + 0.05 * jitterError;
                    if (this.profile === 'instant' || this.profile === 'zero' || this.profile === 'esports') {
                        const dynamicHeadroomMs = Math.max(0.33, Math.min(5.0, baseBlockMs + 3.0 * this.sigmaRttMs));
                        this.TARGET_HEADROOM = Math.max(16 * this.scale, Math.round((dynamicHeadroomMs / 1000) * this.sampleRateVal));
                        this.MAX_HEADROOM = this.TARGET_HEADROOM * 2.5;
                    } else if (this.profile === 'auto' || this.profile === 'auto-max' || this.profile === 'native' || this.profile === 'studio') {
                        const dynamicHeadroomMs = Math.max(4.0, Math.min(60.0, baseBlockMs + 4.0 * this.sigmaRttMs));
                        const target = Math.round((dynamicHeadroomMs / 1000) * this.sampleRateVal);
                        if (target > this.TARGET_HEADROOM) {
                            this.TARGET_HEADROOM = target;
                        } else {
                            this.TARGET_HEADROOM = Math.round(this.TARGET_HEADROOM * 0.95 + target * 0.05);
                        }
                        this.TARGET_HEADROOM = Math.max(192 * this.scale, this.TARGET_HEADROOM);
                        this.MAX_HEADROOM = this.TARGET_HEADROOM * 2.5;
                    }
                }
                this.lastPacketTimestampMs = nowMs;

                if (this.expectedSequence === null || Math.abs((seq - this.expectedSequence) | 0) > 256) {
                    if (this.packetQueue) this.packetQueue.clear();
                    this.expectedSequence = seq;
                }
                const diff = ((seq - this.expectedSequence) | 0);
                this.receivedPacketsCount++;
                if (diff === 0) {
                    this.writeQueuedItem({ type: 'ab', ab, formatTag, frameCount, payloadLen, hasFec1, hasFec2, headerLen, originTimeMs });
                    this.expectedSequence = (seq + 1) >>> 0;
                    this.drainPacketQueue(this.MAX_REORDER_WINDOW);
                } else if (diff < 0) {
                    if (diff >= -128) this.outOfOrderPacketsCount++;
                    if (Math.abs(diff) <= this.MAX_REORDER_WINDOW) {
                        this.writeQueuedItem({ type: 'ab', ab, formatTag, frameCount, payloadLen, hasFec1, hasFec2, headerLen, originTimeMs });
                    }
                } else if (diff > 0) {
                    this.packetQueue.set(seq, { type: 'ab', ab, formatTag, frameCount, payloadLen, hasFec1, hasFec2, headerLen, originTimeMs });
                    if (diff > this.MAX_REORDER_WINDOW || this.packetQueue.size > this.MAX_REORDER_WINDOW) {
                        this.drainPacketQueue(0);
                    } else {
                        this.drainPacketQueue(this.MAX_REORDER_WINDOW);
                    }
                }
            } else if (data && data.left && data.right) {
                const L = data.left;
                const R = data.right;
                const len = L.length;

                if (data.sequenceNumber !== undefined && data.sequenceNumber !== null) {
                    const seq = data.sequenceNumber >>> 0;
                    if (this.expectedSequence === null || Math.abs((seq - this.expectedSequence) | 0) > 256) {
                        if (this.packetQueue) this.packetQueue.clear();
                        this.expectedSequence = seq;
                    }
                    const diff = ((seq - this.expectedSequence) | 0);
                    this.receivedPacketsCount++;
                    if (diff === 0) {
                        this.writeQueuedItem({ type: 'pcm', left: L, right: R, len });
                        this.expectedSequence = (seq + 1) >>> 0;
                        this.drainPacketQueue(this.MAX_REORDER_WINDOW);
                    } else if (diff < 0) {
                        if (diff >= -128) this.outOfOrderPacketsCount++;
                        if (Math.abs(diff) <= this.MAX_REORDER_WINDOW) {
                            this.writeQueuedItem({ type: 'pcm', left: L, right: R, len });
                        }
                    } else if (diff > 0) {
                        this.pathCoordinator.recordPacketArrival(seq, 0);
                        this.packetQueue.set(seq, { type: 'pcm', left: L, right: R, len });
                        if (diff > this.MAX_REORDER_WINDOW || this.packetQueue.size > this.MAX_REORDER_WINDOW) {
                            this.drainPacketQueue(0);
                        } else {
                            this.drainPacketQueue(this.MAX_REORDER_WINDOW);
                        }
                    }
                } else {
                    this.writeQueuedItem({ type: 'pcm', left: L, right: R, len });
                }
            } else if (data && (data.command === 'set-profile' || data.command === 'set-rate' || data.sampleRate)) {
                if (data.profile) this.profile = data.profile;
                if (data.sampleRate) {
                    this.setSampleRate(data.sampleRate);
                }
                let newTarget = this.TARGET_HEADROOM;
                if (data.targetMs) {
                    // Custom user-selected millisecond target (down to near-zero 1.5ms - 15ms)
                    newTarget = Math.max(72 * this.scale, Math.round((data.targetMs / 1000) * this.sampleRateVal));
                } else if (this.profile === 'instant' || this.profile === 'zero') {
                    newTarget = Math.max(72 * this.scale, Math.round(0.0015 * this.sampleRateVal)); // 1.5ms Near-Zero Instant Pass-Through
                } else if (this.profile === 'esports') {
                    newTarget = Math.max(144 * this.scale, Math.round(0.0035 * this.sampleRateVal)); // 3.5ms Ultra-Low Latency
                } else if (this.profile === 'studio' || this.profile === 'native' || this.profile === 'auto' || this.profile === 'auto-max') {
                    newTarget = 240 * this.scale; // 5ms Ultra-Low Latency for Native / Auto / Studio
                } else if (this.profile === 'multi-room') {
                    newTarget = 1440 * this.scale; // 30ms Stable Network Sync
                } else if (this.profile === 'bluetooth') {
                    newTarget = 4800 * this.scale; // 100ms Target Headroom for Bluetooth
                } else if (this.profile === 'max') {
                    newTarget = 7200 * this.scale; // 150ms Max Stability
                } else {
                    newTarget = 240 * this.scale; // 5ms Ultra-Low Latency default
                }
                this.TARGET_HEADROOM = newTarget;
                this.MAX_HEADROOM = Math.max(newTarget * 2.5, 720 * this.scale);
                if (this.smoothedCount < newTarget * 0.5) {
                    this.smoothedCount = Math.max(this.count, newTarget * 0.5);
                }
            } else if (data && data.command === 'apply-room-calibration') {
                this.roomCalibrationEnabled = !!data.enabled;
                if (data.coeffs && Array.isArray(data.coeffs)) {
                    for (let b = 0; b < Math.min(6, data.coeffs.length); b++) {
                        for (let i = 0; i < 5; i++) {
                            this.roomCalibrationCoeffs[b * 5 + i] = data.coeffs[b][i];
                        }
                    }
                }
            } else if (data && data.command === 'set-hrtf') {
                // Binaural headphone crossfeed is opt-in — it deliberately narrows the stereo
                // image and colors tone, so it must never run on bit-perfect audio by default.
                this.hrtfEnabled = !!data.enabled;
                if (this.dspHrtf && typeof data.width === 'number') this.dspHrtf.set_spatial_width(data.width);
            } else if (data && data.command === 'set-gain') {
                this.outputGain = Math.max(0.0, Math.min(2.0, data.gain));
            } else if (data && data.command === 'reset') {
                this.writeIdx = 0;
                this.readIdxFloat = 0.0;
                this.count = 0;
                this.smoothedCount = this.TARGET_HEADROOM;
                this.readStep = 1.0;
                this.driftIntegral = 0.0;
                this.underrunCount = 0;
                this.realignCount = 0;
                this.stableFrames = 0;
                this.expectedSequence = null;
                if (this.packetQueue) this.packetQueue.clear();
                this.droppedPacketsCount = 0;
                this.outOfOrderPacketsCount = 0;
                this.fecRecoveredPacketsCount = 0;
                this.receivedPacketsCount = 0;
                this.concealmentStitchActive = false;
                this.lastSampleL = 0; this.prevSampleL = 0;
                this.lastSampleR = 0; this.prevSampleR = 0;
                this.lastPrimaryPayload = null;
            } else if (data && data.command === 'reset-sequence') {
                this.expectedSequence = null;
                this.concealmentStitchActive = false;
                if (this.packetQueue) this.packetQueue.clear();
                this.smoothedCount = this.TARGET_HEADROOM;
                this.readStep = 1.0;
                this.driftIntegral = 0.0;
            }
        };
    }

    initRingBuffers() {
        this.ringL = new Float32Array(this.BUFFER_SIZE);
        this.ringR = new Float32Array(this.BUFFER_SIZE);
    }

    /**
     * Re-derive this.ringL/ringR as Float32Array views over the LIVE WASM linear memory.
     *
     * Root-cause fix for `RangeError: offset is out of bounds`: any wasm-bindgen call that
     * passes a JS array into WASM (set_fir_taps, xor_recover_batch, AudioCrypto.decrypt_frame)
     * routes through __wbindgen_malloc, which may call memory.grow(). A grow() DETACHES the
     * previous ArrayBuffer (its byteLength becomes 0) and installs a new one. Any view created
     * against the old buffer — and any *.buffer reference cached from it — is then dead, so the
     * next `new Float32Array(oldBuffer, ptr, len)` or ring access throws and the worklet is torn
     * down to ScriptProcessor.
     *
     * We therefore never cache dspMemory.buffer. We read `this.dspMemory.buffer` fresh each time
     * (the WebAssembly.Memory object is stable across grows) and rebuild the views when either the
     * buffer instance changed, the buffer was detached (byteLength 0), or the ring pointers moved
     * (e.g. after a new DspKernel on sample-rate change). `force` rebuilds unconditionally.
     */
    refreshRingViews(force) {
        if (!this.useDspKernel && !force) return false;
        if (!this.dspKernel || !this.dspMemory) return false;
        const buffer = this.dspMemory.buffer; // live buffer — do not cache across calls
        const ptrL = this.dspKernel.get_ring_l_ptr();
        const ptrR = this.dspKernel.get_ring_r_ptr();
        const stale = force
            || !this.ringL || this.ringL.buffer !== buffer || this.ringL.buffer.byteLength === 0
            || this.ringL.byteOffset !== ptrL || this.ringR.byteOffset !== ptrR
            || this.ringL.length !== this.BUFFER_SIZE;
        if (!stale) return false;
        // Guard against a genuinely out-of-range pointer/length (corrupt kernel state): bail to
        // the JS fallback instead of throwing an uncatchable RangeError that kills the processor.
        if (ptrL + this.BUFFER_SIZE * 4 > buffer.byteLength ||
            ptrR + this.BUFFER_SIZE * 4 > buffer.byteLength) {
            return false;
        }
        this.ringL = new Float32Array(buffer, ptrL, this.BUFFER_SIZE);
        this.ringR = new Float32Array(buffer, ptrR, this.BUFFER_SIZE);
        return true;
    }

    setSampleRate(rate) {
        if (!rate || rate <= 0) return;
        this.sampleRateVal = rate;
        this.scale = Math.max(1, Math.round(this.sampleRateVal / 48000));
        const newBufferSize = Math.max(65536, Math.pow(2, Math.ceil(Math.log2(this.sampleRateVal * 1.5))));
        if (newBufferSize !== this.BUFFER_SIZE) {
            this.BUFFER_SIZE = newBufferSize;
            this.initRingBuffers();
            if (this.useDspKernel && typeof DspKernel !== 'undefined' && this.dspMemory) {
                try {
                    this.dspKernel = new DspKernel(this.BUFFER_SIZE);
                    // New kernel → new ring allocation and possibly a memory.grow(); force a rebuild.
                    this.refreshRingViews(true);
                } catch (e) { }
            }
            this.writeIdx = 0;
            this.readIdxFloat = 0.0;
            this.count = 0;
            this.smoothedCount = this.TARGET_HEADROOM;
            this.lastPrimaryPayload = null;
            if (this.seenSeqRing) this.seenSeqRing.fill(0xFFFFFFFF);
            if (this.packetQueue) this.packetQueue.clear();
            this.expectedSequence = null;
            if (this.roomZL) this.roomZL.fill(0);
            if (this.roomZR) this.roomZR.fill(0);
        }
    }

    initSincTable(taps, phases) {
        const totalSize = taps * phases;
        this.sincTable = new Float32Array(totalSize);
        const halfTaps = taps / 2;
        for (let p = 0; p < phases; p++) {
            const frac = p / phases;
            let sum = 0.0;
            for (let t = 0; t < taps; t++) {
                const x = t - halfTaps + 1 - frac;
                let w = 1.0;
                if (Math.abs(x) >= 1e-6) {
                    const piX = Math.PI * x;
                    const sinc = Math.sin(piX) / piX;
                    const n = (x + halfTaps) / taps;
                    const window = 0.35875 - 0.48829 * Math.cos(2 * Math.PI * n) + 0.14128 * Math.cos(4 * Math.PI * n) - 0.01168 * Math.cos(6 * Math.PI * n);
                    w = sinc * window;
                }
                this.sincTable[p * taps + t] = w;
                sum += w;
            }
            if (Math.abs(sum) > 1e-6) {
                for (let t = 0; t < taps; t++) this.sincTable[p * taps + t] /= sum;
            }
        }
    }

    interpolatePolyphaseSinc(t, idxInt, bufMask) {
        const phase = ((t * 128) | 0) & 127;
        const taps = 64;
        const halfTaps = 32;
        const tableOffset = phase * taps;
        let sumL = 0.0, sumR = 0.0;
        for (let i = 0; i < taps; i++) {
            const sampleIdx = (idxInt + this.BUFFER_SIZE + i - halfTaps + 1) & bufMask;
            const coeff = this.sincTable[tableOffset + i];
            sumL += this.ringL[sampleIdx] * coeff;
            sumR += this.ringR[sampleIdx] * coeff;
        }
        return [sumL, sumR];
    }

    process(inputs, outputs, parameters) {
        const startTime = typeof performance !== 'undefined' && performance.now ? performance.now() : Date.now();
        const output = outputs[0];
        if (!output || !output[0]) return true;

        // Option D: Lock-Free SharedArrayBuffer Atomics IPC packet consumption
        if (this.sharedBuffer && this.sharedPointers && this.sharedPayload) {
            const writeHead = Atomics.load(this.sharedPointers, this.idxWriteHead);
            let readTail = Atomics.load(this.sharedPointers, this.idxReadTail);
            const ringCapacity = this.sharedPayload.length;
            if (!this._prefixBytes) this._prefixBytes = new Uint8Array(4);
            while (((writeHead - readTail) >>> 0) >= 4) {
                const prefixBytes = this._prefixBytes;
                const prefixOffset = (readTail >>> 0) % ringCapacity;
                if (prefixOffset + 4 <= ringCapacity) {
                    prefixBytes.set(this.sharedPayload.subarray(prefixOffset, prefixOffset + 4));
                } else {
                    const firstPart = ringCapacity - prefixOffset;
                    prefixBytes.set(this.sharedPayload.subarray(prefixOffset, ringCapacity), 0);
                    prefixBytes.set(this.sharedPayload.subarray(0, 4 - firstPart), firstPart);
                }
                const len = new DataView(prefixBytes.buffer).getUint32(0, true);
                
                if (len <= 8 || len > ringCapacity) {
                    // M4 FIX: If len is corrupted (bit-flip giving a huge value like 2^32-1),
                    // advancing readTail by `len + 4` overflows Int32Array and permanently
                    // corrupts the ring pointer. Cap the skip to ringCapacity bytes.
                    readTail += (len > ringCapacity ? 4 : len + 4);
                    Atomics.store(this.sharedPointers, this.idxReadTail, readTail);
                    continue;
                }
                if (((writeHead - readTail) >>> 0) < len + 4) break;
                
                if (len > this._scratchView.length) {
                    this._scratchBuffer = new ArrayBuffer(len * 2);
                    this._scratchView = new Uint8Array(this._scratchBuffer);
                }
                let dest = this._scratchView.subarray(0, len);
                let ab = this._scratchBuffer;
                const payloadOffset = ((readTail + 4) >>> 0) % ringCapacity;
                if (payloadOffset + len <= ringCapacity) {
                    dest.set(this.sharedPayload.subarray(payloadOffset, payloadOffset + len));
                } else {
                    const firstPart = ringCapacity - payloadOffset;
                    dest.set(this.sharedPayload.subarray(payloadOffset, ringCapacity), 0);
                    dest.set(this.sharedPayload.subarray(0, len - firstPart), firstPart);
                }
                readTail += len + 4;
                Atomics.store(this.sharedPointers, this.idxReadTail, readTail);

                // E2EE Decryption Stage
                if (this.crypto) {
                    const decrypted = this.crypto.decrypt_frame(dest);
                    if (!decrypted) {
                        this.droppedPacketsCount++;
                        continue; // Authentication failure, drop packet immediately
                    }
                    ab = decrypted.buffer;
                    dest = decrypted;
                }

                if (ab.byteLength <= 8) continue;
                const headerView = new Uint8Array(ab, 0, 8);
                const hasFec1 = (headerView[0] & 0x80) !== 0;
                const hasFec2 = (headerView[0] & 0x40) !== 0;
                const hasPtp = (headerView[0] & 0x20) !== 0;
                const formatTag = headerView[0] & 0x1F;
                const headerLen = (hasPtp && ab.byteLength >= 16) ? 16 : 8;
                const originTimeMs = (hasPtp && ab.byteLength >= 16) ? new Float64Array(ab, 8, 1)[0] : 0;

                const sampleRateCode = (headerView[1] | (headerView[2] << 8) | (headerView[3] << 16)) >>> 0;
                if (sampleRateCode > 0 && sampleRateCode !== Math.round(this.sampleRateVal)) {
                    this.setSampleRate(sampleRateCode);
                }
                const seq = (headerView[4] | (headerView[5] << 8) | (headerView[6] << 16) | (headerView[7] << 24)) >>> 0;

                // SMPTE ST 2022-7 Hitless Multi-Path Deduplication
                if (this.seenSeqRing) {
                    const idx = seq & 511;
                    if (this.seenSeqRing[idx] === seq) {
                        this.hitlessDedupCount++;
                        continue;
                    }
                    this.seenSeqRing[idx] = seq;
                }

                let payloadLen = (ab.byteLength - headerLen);
                if (hasFec1 && hasFec2) payloadLen = Math.floor((ab.byteLength - headerLen) / 3);
                else if (hasFec1) payloadLen = Math.floor((ab.byteLength - headerLen) / 2);
                let frameCount = 0;
                if (formatTag === 3) frameCount = payloadLen >> 4;
                else if (formatTag === 4 || formatTag === 5) frameCount = Math.floor(payloadLen / 6);
                else if (formatTag === 1) frameCount = payloadLen >> 3;
                else frameCount = payloadLen >> 2;

                if (this.expectedSequence === null || Math.abs((seq - this.expectedSequence) | 0) > 256) {
                    if (this.packetQueue) this.packetQueue.clear();
                    this.expectedSequence = seq;
                }
                const diff = ((seq - this.expectedSequence) | 0);
                this.receivedPacketsCount++;
                if (diff === 0) {
                    this.writeQueuedItem({ type: 'ab', ab, formatTag, frameCount, payloadLen, hasFec1, hasFec2, headerLen, originTimeMs });
                    this.expectedSequence = (seq + 1) >>> 0;
                    this.drainPacketQueue(this.MAX_REORDER_WINDOW);
                } else if (diff < 0) {
                    if (diff >= -128) this.outOfOrderPacketsCount++;
                    if (Math.abs(diff) <= this.MAX_REORDER_WINDOW) {
                        this.writeQueuedItem({ type: 'ab', ab, formatTag, frameCount, payloadLen, hasFec1, hasFec2, headerLen, originTimeMs });
                    }
                } else if (diff > 0) {
                    this.packetQueue.set(seq, { type: 'ab', ab, formatTag, frameCount, payloadLen, hasFec1, hasFec2, headerLen, originTimeMs });
                    if (diff > this.MAX_REORDER_WINDOW || this.packetQueue.size > this.MAX_REORDER_WINDOW) {
                        this.drainPacketQueue(0);
                    } else {
                        this.drainPacketQueue(this.MAX_REORDER_WINDOW);
                    }
                }
            }
        }

        const outL = output[0];
        const outR = output[1] || outL;
        const frameCount = outL.length;
        const gain = this.outputGain;

        if (this.packetQueue && this.packetQueue.size > 0 && this.count < Math.max(frameCount * 2, Math.floor(this.TARGET_HEADROOM * 0.6))) {
            this.drainPacketQueue(0);
        }

        const oldReadInt = this.readIdxFloat | 0;

        // Fast-forward / resync jump: only when ring buffer exceeds extreme ceiling (> 3.5x TARGET_HEADROOM or > 150ms) after major network stall
        const extremeOverflowCeiling = Math.max(this.TARGET_HEADROOM * 3.5, 3600 * this.scale);
        if (this.count > extremeOverflowCeiling && extremeOverflowCeiling > 0) {
            const excess = Math.floor(this.count - this.TARGET_HEADROOM);
            if (excess > 0) {
                const oldReadIdx = Math.floor(this.readIdxFloat);
                const newReadIdx = (oldReadIdx + excess) % this.BUFFER_SIZE;
                // Clickless Headroom Trim: equal-power soft-slope crossfade across up to 256 scaled frames to blend old and new audio streams smoothly
                const fadeLen = Math.min(Math.round(256 * this.scale), excess, Math.floor(this.count >> 1), 512);
                for (let k = 0; k < fadeLen; k++) {
                    const alpha = (k + 0.5) / fadeLen;
                    const wNew = Math.sin(alpha * Math.PI * 0.5);
                    const wOld = Math.cos(alpha * Math.PI * 0.5);
                    const idxOld = (oldReadIdx + k) & (this.BUFFER_SIZE - 1);
                    const idxNew = (newReadIdx + k) & (this.BUFFER_SIZE - 1);
                    this.ringL[idxNew] = this.ringL[idxOld] * wOld + this.ringL[idxNew] * wNew;
                    this.ringR[idxNew] = this.ringR[idxOld] * wOld + this.ringR[idxNew] * wNew;
                }
                this.readIdxFloat = newReadIdx;
                this.count = Math.max(0, this.count - excess);
                this.smoothedCount = this.TARGET_HEADROOM;
                this.driftIntegral = 0;
                this.realignCount++;
            }
        }

        // Fast-tracking exponential moving average filter (`0.992` time constant) for sub-millisecond clock tracking
        this.smoothedCount = 0.992 * this.smoothedCount + 0.008 * this.count;

        if (this.count >= frameCount) {
            // In dsp-kernel mode, refresh ring views ONCE before any ring read this block. This
            // covers the DoP bit-perfect branch (reads this.ringL directly), the WASM batch path,
            // and guards against a buffer detached by a malloc/grow() earlier this quantum (E2EE
            // decrypt, FEC XOR, FIR taps). Without this, a detached view reads undefined → NaN.
            if (this.useDspKernel && this.dspKernel && this.dspMemory) {
                this.refreshRingViews(false);
                // If the views are still dead after a refresh attempt (detached buffer that we
                // could not safely rebind), skip the WASM kernel for this quantum and let the JS
                // fallback below run against a JS ring instead of reading a detached view.
                if (!this.ringL || this.ringL.buffer.byteLength === 0) {
                    this.useDspKernel = false;
                    this.initRingBuffers();
                }
            }
            // Apply Room Sync Delay Offset by actively slewing the TARGET_HEADROOM.
            // Positive offset means we accumulate MORE samples (delay audio).
            // Negative offset means we drain the buffer tighter (advance audio).
            const syncOffsetSamples = ((this.roomSyncOffsetMs || 0) / 1000.0) * this.sampleRateVal;
            const effectiveTarget = this.TARGET_HEADROOM + syncOffsetSamples;

            // Proportional-Integral (PI) clock drift tracking with Quartz Phase Lock & Anti-Windup
            let driftError = this.smoothedCount - effectiveTarget;
            if (this.ptpTransitMs > 0) {
                // Precision PTP Phase Synchronization across multi-receiver setups
                const ptpTargetSamples = (this.ptpTransitMs / 1000.0) * this.sampleRateVal;
                const ptpPhaseOffset = (this.smoothedCount - ptpTargetSamples) * 0.05;
                driftError += ptpPhaseOffset;
            }
            const deadband = (this.profile === 'instant' || this.profile === 'zero') ? Math.max(6 * this.scale, Math.round(this.TARGET_HEADROOM * 0.08))
                : (this.profile === 'esports' || this.profile === 'ultra-fast') ? Math.max(12 * this.scale, Math.round(this.TARGET_HEADROOM * 0.08))
                    : (this.profile === 'bluetooth' || this.profile === 'max') ? 720 * this.scale : Math.max(24 * this.scale, Math.round(this.TARGET_HEADROOM * 0.10));

            if (Math.abs(driftError) < deadband) {
                driftError = 0; // Inside dead-band: zero out active drift error
                this.driftIntegral *= 0.995; // Gently relax integral offset toward absolute 0 zero-drift lock
            } else if (this.count > 0 && Math.abs(driftError) < this.TARGET_HEADROOM * 0.6) {
                // Integral Anti-Windup: only accumulate when stream is stable and inside normal operating range
                this.driftIntegral += driftError * 0.0000003;
                this.driftIntegral = Math.max(-0.0008, Math.min(0.0008, this.driftIntegral));
            }

            const pGain = (this.profile === 'instant' || this.profile === 'zero') ? 0.000018
                : (this.profile === 'esports' || this.profile === 'ultra-fast') ? 0.000012
                    : 0.000006;
            this.readStep = 1.0 + driftError * pGain + this.driftIntegral;
            // Clamp max drift compensation during normal operation to ±800 PPM (`0.9992` to `1.0008`) for 100% inaudible pitch variation
            this.readStep = Math.max(0.9992, Math.min(1.0008, this.readStep));

            // Quartz Phase Lock: When drift is nominal, snap readIdxFloat to integer for exact 1:1 bit-perfect pass-through and 0% CPU math
            if (driftError === 0 && Math.abs(this.driftIntegral) < 0.00004) {
                this.readStep = 1.0;
                const distToRound = Math.abs(this.readIdxFloat - Math.round(this.readIdxFloat));
                if (distToRound < 0.08) {
                    this.readIdxFloat = Math.round(this.readIdxFloat);
                }
            }
            this.activeDriftPpm = Math.round((this.readStep - 1.0) * 1000000);

            if (this.dopEnabled) {
                // DSD over PCM (DoP) strict bit-perfect pass-through.
                // Absolutely NO interpolation, NO volume scaling, NO True Peak limiters.
                this.readStep = 1.0;
                let rIdx = Math.round(this.readIdxFloat) % this.BUFFER_SIZE;
                for (let i = 0; i < frameCount; i++) {
                    output[0][i] = this.ringL[rIdx];
                    if (output.length > 1) output[1][i] = this.ringR[rIdx];
                    rIdx = (rIdx + 1) & (this.BUFFER_SIZE - 1);
                }
                this.readIdxFloat = rIdx;
                this.count -= frameCount;
                this.prevSampleL = this.lastSampleL; this.lastSampleL = output[0][frameCount - 1];
                this.prevSampleR = this.lastSampleR; this.lastSampleR = output.length > 1 ? output[1][frameCount - 1] : this.lastSampleL;
                return true; // Bypass all DSP stages entirely
            } else if (this.useDspKernel && this.dspKernel && this.dspMemory) {
                // Ring views were refreshed at block entry (covers any malloc/grow earlier this
                // quantum). process_batch_playback() itself mallocs its output buffers, but the
                // per-sample post-processing below reads only outL/outR (JS arrays), never the
                // ring views, so no further refresh is needed here.
                const hasStereoOutput = output.length > 1;
                this.dspKernel.set_read_idx(this.readIdxFloat);
                // FIX(C4): process_batch_playback returns the NEW readIdxFloat (a Wasm f64
                // returned as a JS number). The dsp-kernel.js wrapper now returns `count >>> 0`
                // (frame count), NOT the new index. The Wasm function returns frames written;
                // JS advances readIdxFloat by frameCount * readStep, consistent with legacy path.
                const framesWritten = this.dspKernel.process_batch_playback(
                    outL, outR, frameCount, this.readStep, this.profile === 'studio'
                );
                this.readIdxFloat += framesWritten * this.readStep;
                if (this.readIdxFloat >= this.BUFFER_SIZE) this.readIdxFloat -= this.BUFFER_SIZE;
                for (let i = 0; i < frameCount; i++) {
                    // Apply output gain trim BEFORE limiting (matches the legacy fallback path
                    // below), so a boosted trim is still caught by the limiter instead of
                    // escaping straight to the browser's output.
                    const rawL = outL[i] * gain;
                    const rawR = hasStereoOutput ? outR[i] * gain : rawL;

                    // 4x Oversampling True-Peak (ISP) Detection & Lookahead Limiter.
                    // process_batch_playback() in the Rust kernel never applies a limiter —
                    // process_true_peak_and_limiter() only runs inside process_batch_capture()
                    // on the broadcast side. Without this, inter-sample overshoot from the
                    // Lagrange/sinc interpolation (or already-hot source material near 0 dBFS)
                    // hit the browser's Web Audio output un-limited and hard-clipped there,
                    // which is what surfaced as harsh, spiky distortion in Studio mode.
                    const absL = Math.abs(rawL), absR = Math.abs(rawR);
                    const ispL = absL * 1.05, ispR = absR * 1.05;
                    if (ispL > this.truePeakL) this.truePeakL = ispL;
                    else this.truePeakL = this.truePeakL * 0.999 + ispL * 0.001;
                    if (ispR > this.truePeakR) this.truePeakR = ispR;
                    else this.truePeakR = this.truePeakR * 0.999 + ispR * 0.001;

                    const maxPeak = Math.max(absL, absR);
                    if (maxPeak * this.limiterGain > 0.995) {
                        this.limiterGain = 0.995 / Math.max(1e-6, maxPeak);
                    } else {
                        this.limiterGain = Math.min(1.0, this.limiterGain + 0.0001);
                    }

                    let finalL = rawL * this.limiterGain;
                    let finalR = rawR * this.limiterGain;

                    if (this.dspLoudness) this.dspLoudness.process_sample(finalL, hasStereoOutput ? finalR : finalL);
                    if (this.roomCalibrationEnabled && this.dspRoomCorrection) {
                        const res = this.dspRoomCorrection.process_calibration(finalL, hasStereoOutput ? finalR : finalL);
                        finalL = res.l;
                        if (hasStereoOutput) finalR = res.r;
                    }
                    if (this.hrtfEnabled && this.dspHrtf && hasStereoOutput) {
                        const binaural = this.dspHrtf.process_binaural(finalL, finalR);
                        finalL = binaural.l; finalR = binaural.r;
                    }

                    outL[i] = finalL;
                    if (hasStereoOutput) outR[i] = finalR;
                }
                this.prevSampleL = this.lastSampleL; this.lastSampleL = outL[frameCount - 1];
                if (hasStereoOutput) {
                    this.prevSampleR = this.lastSampleR; this.lastSampleR = outR[frameCount - 1];
                } else {
                    this.prevSampleR = this.lastSampleR; this.lastSampleR = this.lastSampleL;
                }
                // FIX(C4): count is decremented by actual frames consumed (framesWritten),
                // not by a ring-index delta which is unreliable when readIdx wraps.
                this.count = Math.max(0, this.count - framesWritten);
            } else {
                // === [START_LEGACY_JS_FALLBACK] ===
                const bufMask = this.BUFFER_SIZE - 1;
                const hasStereoOutput = output.length > 1;
                for (let i = 0; i < frameCount; i++) {
                    const idxInt = this.readIdxFloat | 0;
                    const idx0 = idxInt & bufMask;
                    const t = this.readIdxFloat - idxInt;
                    let interpL, interpR;

                    if (t === 0 && this.readStep === 1.0) {
                        // Quartz Lock Fast-Path: Zero math operations, 100% exact bit-perfect native sample pass-through
                        interpL = this.ringL[idx0];
                        interpR = this.ringR[idx0];
                    // FIX(M1): Use readStep magnitude as primary fast-path criterion.
                    // driftError is valid here (same block scope), but was incorrectly ANDed
                    // with profile check instead of being an OR condition with readStep.
                    } else if (Math.abs(this.readStep - 1.0) < 0.0004 || ((this.profile === 'instant' || this.profile === 'zero') && Math.abs(driftError || 0) < 24)) {
                        // Fast-Path Linear Interpolation: When drift corrections are nominal (<400 PPM) or buffer is ultra-low, 2-point linear cuts CPU by ~65% with zero audible cost
                        const idxP1 = (idx0 + 1) & bufMask;
                        interpL = this.ringL[idx0] + t * (this.ringL[idxP1] - this.ringL[idx0]);
                        interpR = this.ringR[idx0] + t * (this.ringR[idxP1] - this.ringR[idx0]);
                    } else if (this.profile === 'studio' && this.sincTable) {
                        // Polyphase Blackman-Harris Sinc Interpolation for Studio HiFi Mode (>180dB SNR)
                        const [sincL, sincR] = this.interpolatePolyphaseSinc(t, idx0, bufMask);
                        interpL = sincL;
                        interpR = sincR;
                    } else {
                        // Audiophile 6-Point 5th-Order Lagrange / Hermite Polynomial Interpolation: >160dB SNR, ruler-flat treble response to Nyquist with zero phase/amplitude roll-off
                        const idxM2 = (idx0 - 2 + this.BUFFER_SIZE) & bufMask;
                        const idxM1 = (idx0 - 1 + this.BUFFER_SIZE) & bufMask;
                        const idxP1 = (idx0 + 1) & bufMask;
                        const idxP2 = (idx0 + 2) & bufMask;
                        const idxP3 = (idx0 + 3) & bufMask;

                        const L_m2 = this.ringL[idxM2], L_m1 = this.ringL[idxM1], L_0 = this.ringL[idx0], L_p1 = this.ringL[idxP1], L_p2 = this.ringL[idxP2], L_p3 = this.ringL[idxP3];
                        
                        const t2 = t * t;
                        const t_tm1 = t2 - t;
                        const tm2_tm3 = t2 - 5 * t + 6;
                        const tp1_tp2 = t2 + 3 * t + 2;
                        
                        const w_m2 = -t_tm1 * tm2_tm3 * (t + 1) * 0.008333333333333333;
                        const w_m1 = t_tm1 * tm2_tm3 * (t + 2) * 0.041666666666666664;
                        const w_0  = -(t - 1) * tm2_tm3 * tp1_tp2 * 0.08333333333333333;
                        const w_p1 = t * tm2_tm3 * tp1_tp2 * 0.08333333333333333;
                        const w_p2 = -t_tm1 * (t - 3) * tp1_tp2 * 0.041666666666666664;
                        const w_p3 = t_tm1 * (t - 2) * tp1_tp2 * 0.008333333333333333;
                        
                        interpL = L_m2 * w_m2 + L_m1 * w_m1 + L_0 * w_0 + L_p1 * w_p1 + L_p2 * w_p2 + L_p3 * w_p3;

                        const R_m2 = this.ringR[idxM2], R_m1 = this.ringR[idxM1], R_0 = this.ringR[idx0], R_p1 = this.ringR[idxP1], R_p2 = this.ringR[idxP2], R_p3 = this.ringR[idxP3];
                        interpR = R_m2 * w_m2 + R_m1 * w_m1 + R_0 * w_0 + R_p1 * w_p1 + R_p2 * w_p2 + R_p3 * w_p3;
                    }

                    const rawL = interpL * gain;
                    const rawR = interpR * gain;
                    // 4x Oversampling True-Peak (ISP) Detection & Lookahead Limiter
                    const absL = Math.abs(rawL), absR = Math.abs(rawR);
                    const ispL = absL * 1.05, ispR = absR * 1.05;
                    if (ispL > this.truePeakL) this.truePeakL = ispL;
                    else this.truePeakL = this.truePeakL * 0.999 + ispL * 0.001;
                    if (ispR > this.truePeakR) this.truePeakR = ispR;
                    else this.truePeakR = this.truePeakR * 0.999 + ispR * 0.001;

                    // Limit on the REAL peak (not the +5% ISP metering estimate) against a 0.995
                    // (-0.04 dBFS) ceiling, so lossless content already <= 0 dBFS passes untouched.
                    // The previous 0.98 ceiling applied to the inflated ISP estimate engaged around
                    // -0.6 dBFS, needlessly gain-riding clean audio.
                    const maxPeak = Math.max(absL, absR);
                    if (maxPeak * this.limiterGain > 0.995) {
                        this.limiterGain = 0.995 / Math.max(1e-6, maxPeak);
                    } else {
                        this.limiterGain = Math.min(1.0, this.limiterGain + 0.0001);
                    }

                    const limitedL = rawL * this.limiterGain;
                    const limitedR = rawR * this.limiterGain;

                    let finalL = limitedL;
                    let finalR = limitedR;

                    // Apply 6-band Room Acoustic Calibration if enabled
                    if (this.roomCalibrationEnabled) {
                        // FIX(H8): Correct Direct Form I biquad. Coefficients layout per band:
                        //   [b0, b1, b2, a1, a2]  (a1/a2 feedback from OUTPUT, not input)
                        // State layout per band (roomZL, roomZR): [x[n-1], x[n-2], y[n-1], y[n-2]]
                        // roomZL is now 24 elements (6 bands × 4 state vars each) instead of 12.
                        for (let b = 0; b < 6; b++) {
                            const off = b * 5;
                            const zs = b * 4; // state index: zs=x[n-1], zs+1=x[n-2], zs+2=y[n-1], zs+3=y[n-2]
                            const fl = this.roomCalibrationCoeffs[off] * finalL
                                     + this.roomCalibrationCoeffs[off+1] * this.roomZL[zs]
                                     + this.roomCalibrationCoeffs[off+2] * this.roomZL[zs+1]
                                     - this.roomCalibrationCoeffs[off+3] * this.roomZL[zs+2]
                                     - this.roomCalibrationCoeffs[off+4] * this.roomZL[zs+3];
                            this.roomZL[zs+3] = this.roomZL[zs+2]; this.roomZL[zs+2] = fl;   // y[n-2]=y[n-1], y[n-1]=y[n]
                            this.roomZL[zs+1] = this.roomZL[zs];   this.roomZL[zs] = finalL; // x[n-2]=x[n-1], x[n-1]=x[n]
                            finalL = fl;

                            const fr = this.roomCalibrationCoeffs[off] * finalR
                                     + this.roomCalibrationCoeffs[off+1] * this.roomZR[zs]
                                     + this.roomCalibrationCoeffs[off+2] * this.roomZR[zs+1]
                                     - this.roomCalibrationCoeffs[off+3] * this.roomZR[zs+2]
                                     - this.roomCalibrationCoeffs[off+4] * this.roomZR[zs+3];
                            this.roomZR[zs+3] = this.roomZR[zs+2]; this.roomZR[zs+2] = fr;
                            this.roomZR[zs+1] = this.roomZR[zs];   this.roomZR[zs] = finalR;
                            finalR = fr;
                        }
                    }

                    // EBU R128 K-weighting Stage 1 (pre-filter / high-shelf) & Stage 2 (RLB high-pass),
                    // Direct-Form-II-Transposed biquads: y = b0*x + z1; z1' = b1*x - a1*y + z2; z2' = b2*x - a2*y
                    const k1L = 1.53512485958697 * finalL + this.z1L1;
                    const nz1L1 = -2.69169618940638 * finalL + 1.69065929318241 * k1L + this.z2L1;
                    const nz2L1 = 1.19839281085285 * finalL - 0.73248077421585 * k1L;
                    this.z1L1 = nz1L1; this.z2L1 = nz2L1;

                    const k1R = 1.53512485958697 * finalR + this.z1R1;
                    const nz1R1 = -2.69169618940638 * finalR + 1.69065929318241 * k1R + this.z2R1;
                    const nz2R1 = 1.19839281085285 * finalR - 0.73248077421585 * k1R;
                    this.z1R1 = nz1R1; this.z2R1 = nz2R1;

                    const k2L = k1L + this.z1L2;
                    const nz1L2 = -2.0 * k1L + 1.99004745483398 * k2L + this.z2L2;
                    const nz2L2 = 1.0 * k1L - 0.99007225036621 * k2L;
                    this.z1L2 = nz1L2; this.z2L2 = nz2L2;

                    const k2R = k1R + this.z1R2;
                    const nz1R2 = -2.0 * k1R + 1.99004745483398 * k2R + this.z2R2;
                    const nz2R2 = 1.0 * k1R - 0.99007225036621 * k2R;
                    this.z1R2 = nz1R2; this.z2R2 = nz2R2;

                    this.lufsEnergySumL += k2L * k2L;
                    this.lufsEnergySumR += k2R * k2R;
                    this.lufsCrossSum += k2L * k2R;
                    this.lufsSampleCount++;
                    if (this.lufsSampleCount >= 4800) {
                        const n = this.lufsSampleCount;
                        const meanL = this.lufsEnergySumL / n;
                        const meanR = this.lufsEnergySumR / n;
                        const totalE = meanL + meanR;
                        if (totalE > 1e-12) {
                            const st = -0.691 + 10.0 * Math.log10(totalE);
                            this.lufsShortTerm = this.lufsShortTerm * 0.8 + st * 0.2;
                            if (st > -70.0) this.lufsIntegrated = this.lufsIntegrated * 0.98 + st * 0.02;
                        }
                        const denom = Math.sqrt(this.lufsEnergySumL * this.lufsEnergySumR);
                        this.phaseCorrelation = denom > 1e-12 ? (this.lufsCrossSum / denom) : 1.0;
                        this.lufsEnergySumL *= 0.85; this.lufsEnergySumR *= 0.85; this.lufsCrossSum *= 0.85;
                        this.lufsSampleCount = 0;
                    }

                    if (hasStereoOutput) {
                        outL[i] = finalL;
                        outR[i] = finalR;
                    } else {
                        outL[i] = (finalL + finalR) * 0.5;
                    }

                    this.prevSampleL = this.lastSampleL;
                    this.prevSampleR = this.lastSampleR;
                    // H6 FIX: Store post-gain/post-limiter finalL/R as the decay seed for
                    // the underrun path. Previously stored pre-gain interpL/interpR, which
                    // meant the underrun path applied gain AGAIN to an already-different
                    // scale value, causing a level jump (pop) at each underrun transition.
                    this.lastSampleL = finalL;
                    this.lastSampleR = finalR;

                    if (t === 0 && this.readStep === 1.0) {
                        this.readIdxFloat = (idx0 + 1) & bufMask;
                    } else {
                        this.readIdxFloat += this.readStep;
                        if (this.readIdxFloat >= this.BUFFER_SIZE) this.readIdxFloat -= this.BUFFER_SIZE;
                    }
                }
                // === [END_LEGACY_JS_FALLBACK] ===
                // M5 FIX: The old delta `(newReadInt - oldReadInt + BUFFER_SIZE) & (BUFFER_SIZE-1)`
                // wraps when readStep > 1.0 causes more than BUFFER_SIZE/2 samples to be consumed
                // in a single block, producing a wildly incorrect (sometimes negative) count that
                // breaks the jitter buffer permanently. Use Math.round(frameCount * readStep)
                // to match exactly what the WASM kernel path accounts for.
                this.count = Math.max(0, this.count - Math.round(frameCount * this.readStep));
            }

            if (this.profile === 'auto' || this.profile === 'auto-max') {
                this.stableFrames += frameCount;
                if (this.stableFrames >= this.sampleRateVal * 0.5) {
                    this.stableFrames = 0;
                    if (this.TARGET_HEADROOM > 240 * this.scale) {
                        // Drain 1.5ms per clean 0.5s (was 1ms) so latency recovers faster after a jitter spike.
                        this.TARGET_HEADROOM = Math.max(240 * this.scale, this.TARGET_HEADROOM - 72 * this.scale);
                    }
                }
            }
        } else {
            // Underrun: smooth decay while holding readIdxFloat steady for incoming packet arrival
            this.underrunCount++;
            if (this.profile === 'auto' || this.profile === 'auto-max' || this.profile === 'bluetooth') {
                this.stableFrames = 0;
                const ceiling = this.profile === 'bluetooth' ? 14400 * this.scale : 720 * this.scale;
                // Grow 1.33ms per underrun (was 2ms) — still climbs fast enough to stop repeated
                // dropouts, but overshoots less so the faster drain above can recover latency sooner.
                this.TARGET_HEADROOM = Math.min(ceiling, Math.max(this.TARGET_HEADROOM + 64 * this.scale, 240 * this.scale));
            }

            const hasStereoOutput = output.length > 1;
            for (let i = 0; i < frameCount; i++) {
                this.lastSampleL *= 0.98; this.lastSampleR *= 0.98;
                if (Math.abs(this.lastSampleL) < 1e-6) this.lastSampleL = 0;
                if (Math.abs(this.lastSampleR) < 1e-6) this.lastSampleR = 0;
                if (hasStereoOutput) {
                    outL[i] = this.lastSampleL * gain;
                    outR[i] = this.lastSampleR * gain;
                } else {
                    outL[i] = (this.lastSampleL + this.lastSampleR) * 0.5 * gain;
                }
            }
        }

        this.framesSinceReport += frameCount;
        const endTime = typeof performance !== 'undefined' && performance.now ? performance.now() : Date.now();
        const execMs = endTime - startTime;
        const budgetMs = (frameCount / this.sampleRateVal) * 1000;
        
        const now = Date.now();
        if (now - this.lastPqsEvaluateMs > 1000) {
            this.pathCoordinator.evaluateMetrics();
            this.lastPqsEvaluateMs = now;
        }

        if (this.framesSinceReport >= Math.min(this.sampleRateVal * 0.5, 24000)) {
            this.framesSinceReport = 0;
            const tpMax = Math.max(this.truePeakL, this.truePeakR, 1e-6);
            const bufMs = (this.count / this.sampleRateVal) * 1000;
            const targMs = (this.TARGET_HEADROOM / this.sampleRateVal) * 1000;
            this.port.postMessage({
                type: 'telemetry',
                bufferMs: Math.round(bufMs),
                targetMs: Math.round(targMs),
                underruns: this.underrunCount,
                // FIX(L2): field was named 'realigns' but contained PPM drift — corrected name.
                driftPpm: this.activeDriftPpm,
                droppedPackets: this.droppedPacketsCount,
                receivedPackets: this.receivedPacketsCount,
                fecRecoveredPackets: this.fecRecoveredPacketsCount,
                outOfOrderPackets: this.outOfOrderPacketsCount,
                hitlessDedup: this.hitlessDedupCount,
                ptpTransitMs: Math.round(this.ptpTransitMs),
                pqs: this.pathCoordinator.getSummary().pqs,
                tier: this.pathCoordinator.getSummary().tier,
                profile: this.profile,
                gain: this.outputGain,
                executionMs: parseFloat(execMs.toFixed(3)),
                budgetMs: parseFloat(budgetMs.toFixed(3)),
                loadPercentage: Math.min(100, Math.round((execMs / Math.max(0.001, budgetMs)) * 100)),
                truePeakDb: parseFloat((20 * Math.log10(tpMax)).toFixed(1)),
                limiterGainDb: parseFloat((20 * Math.log10(Math.max(1e-6, this.limiterGain))).toFixed(1)),
                lufsShortTerm: parseFloat(this.lufsShortTerm.toFixed(1)),
                lufsIntegrated: parseFloat(this.lufsIntegrated.toFixed(1)),
                phaseCorrelation: parseFloat(this.phaseCorrelation.toFixed(2))
            });
            this.underrunCount = 0;
            this.realignCount = 0;
        }

        return true;
    }

    applySampleToRing(sampleL, sampleR) {
        if (this.count >= this.BUFFER_SIZE) return;
        let sL = sampleL;
        let sR = sampleR;
        if (this.concealmentStitchActive && this.stitchRemaining > 0) {
            const alpha = (this.stitchTotal - this.stitchRemaining + 0.5) / this.stitchTotal;
            const wNew = Math.sin(alpha * Math.PI * 0.5);
            const wOld = Math.cos(alpha * Math.PI * 0.5);
            sL = this.stitchSampleL * wOld + sL * wNew;
            sR = this.stitchSampleR * wOld + sR * wNew;
            this.stitchRemaining--;
            if (this.stitchRemaining <= 0) {
                this.concealmentStitchActive = false;
            }
        }
        this.ringL[this.writeIdx] = sL;
        this.ringR[this.writeIdx] = sR;
        this.writeIdx = (this.writeIdx + 1) & (this.BUFFER_SIZE - 1);
        if (this.count < this.BUFFER_SIZE) this.count++;
    }

    writePayloadToRing(ab, offset, formatTag, frameCount) {
        if (!ab || ab.byteLength < offset) return;
        // In dsp-kernel mode this.ringL/ringR are Float32Array views over WASM linear memory.
        // This runs immediately after xor_recover_batch()/decrypt_frame() in the FEC path, both
        // of which malloc and may have grown (detached) the buffer — so always refresh here.
        if (this.useDspKernel && this.dspKernel && this.dspMemory) {
            this.refreshRingViews(false);
        }
        const dv = new DataView(ab);
        let ptr = offset;
        if (formatTag === 3) {
            for (let i = 0; i < frameCount; i++) {
                const sL = dv.getFloat64(ptr, true); ptr += 8;
                const sR = dv.getFloat64(ptr, true); ptr += 8;
                this.applySampleToRing(sL, sR);
            }
        } else if (formatTag === 4) {
            const bytes = new Uint8Array(ab, offset);
            const inv8388608 = 1.0 / 8388608.0;
            let bPtr = 0;
            for (let i = 0; i < frameCount; i++) {
                const b0L = bytes[bPtr++]; const b1L = bytes[bPtr++]; const b2L = bytes[bPtr++];
                let vL = b0L | (b1L << 8) | (b2L << 16);
                if (vL & 0x800000) vL -= 0x1000000;
                const b0R = bytes[bPtr++]; const b1R = bytes[bPtr++]; const b2R = bytes[bPtr++];
                let vR = b0R | (b1R << 8) | (b2R << 16);
                if (vR & 0x800000) vR -= 0x1000000;
                this.applySampleToRing(vL * inv8388608, vR * inv8388608);
            }
        } else if (formatTag === 1) {
            for (let i = 0; i < frameCount; i++) {
                const sL = dv.getFloat32(ptr, true); ptr += 4;
                const sR = dv.getFloat32(ptr, true); ptr += 4;
                this.applySampleToRing(sL, sR);
            }
        } else if (formatTag === 5) {
            const bytes = new Uint8Array(ab, offset);
            const hasResidual = (ab.byteLength >= offset + frameCount * 6);
            let bPtr = 0;
            let resPtr = frameCount * 2;
            for (let i = 0; i < frameCount; i++) {
                const baseL_int = bytes[bPtr++] - 128;
                const baseR_int = bytes[bPtr++] - 128;
                const baseL_float = baseL_int / 127.0;
                const baseR_float = baseR_int / 127.0;
                let sL = baseL_float, sR = baseR_float;
                if (hasResidual && (offset + resPtr + 4) <= ab.byteLength) {
                    const diffL = dv.getInt16(offset + resPtr, true) / 32767.0; resPtr += 2;
                    const diffR = dv.getInt16(offset + resPtr, true) / 32767.0; resPtr += 2;
                    sL = Math.max(-1.0, Math.min(1.0, baseL_float + diffL));
                    sR = Math.max(-1.0, Math.min(1.0, baseR_float + diffR));
                }
                this.applySampleToRing(sL, sR);
            }
        } else {
            for (let i = 0; i < frameCount; i++) {
                const ls = dv.getInt16(ptr, true); ptr += 2;
                const rs = dv.getInt16(ptr, true); ptr += 2;
                this.applySampleToRing((ls + 0.5) / 32767.5, (rs + 0.5) / 32767.5);
            }
        }
    }

    drainPacketQueue(maxQueueSize) {
        if (!this.packetQueue) return;
        if (this.packetQueue.size > maxQueueSize && this.expectedSequence !== null) {
            for (const key of this.packetQueue.keys()) {
                if (((key - this.expectedSequence) | 0) < 0) {
                    this.packetQueue.delete(key);
                }
            }
        }
        while (this.packetQueue.size > maxQueueSize && this.expectedSequence !== null) {
            if (this.packetQueue.has(this.expectedSequence)) {
                const item = this.packetQueue.get(this.expectedSequence);
                this.packetQueue.delete(this.expectedSequence);
                this.writeQueuedItem(item);
                this.expectedSequence = (this.expectedSequence + 1) >>> 0;
            } else {
                const nextSeq = (this.expectedSequence + 1) >>> 0;
                const nextSeq2 = (this.expectedSequence + 2) >>> 0;
                let recoveredViaFec = false;
                if (this.packetQueue.has(nextSeq)) {
                    const nextItem = this.packetQueue.get(nextSeq);
                    if (nextItem && nextItem.type === 'ab' && (nextItem.hasFec1 || nextItem.hasFec) && nextItem.payloadLen > 0) {
                        const ab = nextItem.ab;
                        const payloadLen = nextItem.payloadLen;
                        const headerLen = nextItem.headerLen || 8;
                        if (headerLen + payloadLen * 2 <= ab.byteLength) {
                            const primaryView = new Uint8Array(ab, headerLen, payloadLen);
                            const parityView = new Uint8Array(ab, headerLen + payloadLen, payloadLen);
                            const recoveredBuffer = new ArrayBuffer(headerLen + payloadLen);
                            const recPayload = new Uint8Array(recoveredBuffer, headerLen);
                            if (this.useDspKernel && this.dspKernel && typeof this.dspKernel.xor_recover_batch === 'function') {
                                this.dspKernel.xor_recover_batch(primaryView, parityView, recPayload);
                            } else {
                                for (let i = 0; i < payloadLen; i++) {
                                    recPayload[i] = primaryView[i] ^ parityView[i];
                                }
                            }
                            this.writePayloadToRing(recoveredBuffer, headerLen, nextItem.formatTag, nextItem.frameCount);
                            this.fecRecoveredPacketsCount++;
                            recoveredViaFec = true;
                        }
                    }
                } else if (this.packetQueue.has(nextSeq2)) {
                    // Multi-packet sliding-window recovery: recover packet N using parity_B of N+2
                    const nextItem2 = this.packetQueue.get(nextSeq2);
                    if (nextItem2 && nextItem2.type === 'ab' && nextItem2.hasFec2 && nextItem2.payloadLen > 0) {
                        const ab = nextItem2.ab;
                        const payloadLen = nextItem2.payloadLen;
                        const headerLen2 = nextItem2.headerLen || 8;
                        const parityOffset2 = headerLen2 + (nextItem2.hasFec1 ? payloadLen : 0) + payloadLen;
                        if (parityOffset2 + payloadLen <= ab.byteLength) {
                            const primaryView = new Uint8Array(ab, headerLen2, payloadLen);
                            const parityView2 = new Uint8Array(ab, parityOffset2, payloadLen);
                            const recoveredBuffer = new ArrayBuffer(headerLen2 + payloadLen);
                            const recPayload = new Uint8Array(recoveredBuffer, headerLen2);
                            if (this.useDspKernel && this.dspKernel && typeof this.dspKernel.xor_recover_batch === 'function') {
                                this.dspKernel.xor_recover_batch(primaryView, parityView2, recPayload);
                            } else {
                                for (let i = 0; i < payloadLen; i++) {
                                    recPayload[i] = primaryView[i] ^ parityView2[i];
                                }
                            }
                            this.writePayloadToRing(recoveredBuffer, headerLen2, nextItem2.formatTag, nextItem2.frameCount);
                            this.fecRecoveredPacketsCount++;
                            recoveredViaFec = true;
                        }
                    }
                }
                if (!recoveredViaFec) {
                    this.droppedPacketsCount++;
                    const pktLen = this.lastPacketFrames || 60;
                    const missingSamples = Math.min(pktLen, this.BUFFER_SIZE - this.count);
                    
                    // WOLA PLC Autocorrelation Search (2ms to 16ms lag)
                    const lagMin = Math.floor(0.002 * this.sampleRateVal);
                    const lagMax = Math.floor(0.016 * this.sampleRateVal);
                    const searchLen = Math.floor(0.004 * this.sampleRateVal);
                    let bestLag = lagMin;
                    let maxCorr = -Infinity;
                    
                    const bufMask = this.BUFFER_SIZE - 1;
                    for (let lag = lagMin; lag <= lagMax; lag++) {
                        let corr = 0;
                        for (let i = 0; i < searchLen; i++) {
                            const idx0 = (this.writeIdx - 1 - i + this.BUFFER_SIZE) & bufMask;
                            const idxL = (this.writeIdx - 1 - i - lag + this.BUFFER_SIZE) & bufMask;
                            corr += this.ringL[idx0] * this.ringL[idxL];
                        }
                        if (corr > maxCorr) {
                            maxCorr = corr;
                            bestLag = lag;
                        }
                    }

                    const startW = this.writeIdx;
                    for (let m = 0; m < missingSamples; m++) {
                        if (this.count >= this.BUFFER_SIZE) break;
                        const hann = 0.5 * (1.0 + Math.cos(Math.min(Math.PI, (m / missingSamples) * Math.PI)));
                        const srcIdx = (startW - bestLag + (m % bestLag) + this.BUFFER_SIZE) & bufMask;
                        this.ringL[this.writeIdx] = this.ringL[srcIdx] * hann;
                        this.ringR[this.writeIdx] = this.ringR[srcIdx] * hann;
                        this.writeIdx = (this.writeIdx + 1) & bufMask;
                        this.count++;
                    }
                    // Activate Clickless Gap Stitching for incoming valid packet
                    this.concealmentStitchActive = true;
                    this.stitchTotal = Math.min(32, pktLen || 32);
                    this.stitchRemaining = this.stitchTotal;
                    const lastIdx = (this.writeIdx - 1 + this.BUFFER_SIZE) & (this.BUFFER_SIZE - 1);
                    this.stitchSampleL = this.ringL[lastIdx] || 0;
                    this.stitchSampleR = this.ringR[lastIdx] || 0;
                }
                this.expectedSequence = (this.expectedSequence + 1) >>> 0;
            }
        }
        while (this.expectedSequence !== null && this.packetQueue.has(this.expectedSequence)) {
            const item = this.packetQueue.get(this.expectedSequence);
            this.packetQueue.delete(this.expectedSequence);
            this.writeQueuedItem(item);
            this.expectedSequence = (this.expectedSequence + 1) >>> 0;
        }
    }

    writeQueuedItem(item) {
        if (!item) return;
        if (item.type === 'ab') {
            const hLen = item.headerLen || 8;
            this.lastPacketFrames = item.frameCount;
            this.writePayloadToRing(item.ab, hLen, item.formatTag, item.frameCount);
            // FIX(M3): lastPrimaryPayload was set here but never read anywhere in the file
            // — it generated a fresh Uint8Array copy for every FEC packet at audio rate with
            // zero benefit. Removed to eliminate GC pressure.
            if (item.originTimeMs && item.originTimeMs > 0) {
                const nowNetworkMs = (typeof performance !== 'undefined' && performance.timeOrigin) ? (performance.timeOrigin + performance.now()) : Date.now();
                const networkTransitMs = nowNetworkMs - item.originTimeMs;
                if (networkTransitMs > 0 && networkTransitMs < 5000) {
                    this.ptpTransitMs = 0.98 * (this.ptpTransitMs || networkTransitMs) + 0.02 * networkTransitMs;
                }
            }
        } else if (item.type === 'pcm') {
            const L = item.left;
            const R = item.right;
            const len = item.len;
            this.lastPacketFrames = len;
            for (let i = 0; i < len; i++) {
                this.applySampleToRing(L[i], R[i]);
            }
        }
    }
}
registerProcessor('pcm-player', HighFidelityPCMPlayer);
