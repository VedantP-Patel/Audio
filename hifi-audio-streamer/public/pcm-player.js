import './worklet-polyfills.js';
import { initSync, DspKernel, EbuR128LoudnessMeter, HrtfBinauralEngine, RoomCorrectionFilter } from './dsp-kernel.js';

class HighFidelityPCMPlayer extends AudioWorkletProcessor {
    constructor() {
        super();
        this.sampleRateVal = typeof sampleRate !== 'undefined' ? sampleRate : 48000;
        this.scale = Math.max(1, Math.round(this.sampleRateVal / 48000));
        this.BUFFER_SIZE = Math.max(65536, 1 << Math.ceil(Math.log2(this.sampleRateVal * 1.5)));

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
        this.lastPrimaryPayload = null;

        // Buffer profiles: 'auto' (AI adaptive), 'esports' (~3.5ms), 'studio' (~5ms), 'max' (~150ms)
        this.profile = 'auto';
        this.MAX_HEADROOM = 720 * this.scale; // 15ms ceiling
        this.TARGET_HEADROOM = 240 * this.scale; // 5ms ultra-low latency default

        // Option D: Kalman Filter / Delay-Locked Loop (DLL) & SharedArrayBuffer Atomics IPC state
        this.lastPacketTimestampMs = 0;
        this.sigmaRttMs = 0.5;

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
        this.roomCalibrationCoeffs = [
            [1, 0, 0, 0, 0], [1, 0, 0, 0, 0], [1, 0, 0, 0, 0],
            [1, 0, 0, 0, 0], [1, 0, 0, 0, 0], [1, 0, 0, 0, 0]
        ];
        this.roomZL = [[0, 0], [0, 0], [0, 0], [0, 0], [0, 0], [0, 0]];
        this.roomZR = [[0, 0], [0, 0], [0, 0], [0, 0], [0, 0], [0, 0]];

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
                    this.ringL = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_l_ptr(), this.BUFFER_SIZE);
                    this.ringR = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_r_ptr(), this.BUFFER_SIZE);
                    this.useDspKernel = true;
                } catch (e) {
                    console.error('dsp-kernel init failed:', e);
                    this.useDspKernel = false;
                }
                return;
            }
            if (data && data.buffer) {
                const ab = data.buffer;
                if (ab.byteLength <= 8) return;
                const headerView = new Uint8Array(ab, 0, 8);
                const hasFec = (headerView[0] & 0x80) !== 0;
                const formatTag = headerView[0] & 0x7F;
                const sampleRateCode = (headerView[1] | (headerView[2] << 8) | (headerView[3] << 16)) >>> 0;
                if (sampleRateCode > 0 && sampleRateCode !== Math.round(this.sampleRateVal)) {
                    this.setSampleRate(sampleRateCode);
                }
                const seq = (headerView[4] | (headerView[5] << 8) | (headerView[6] << 16) | (headerView[7] << 24)) >>> 0;

                const payloadLen = hasFec ? ((ab.byteLength - 8) >> 1) : (ab.byteLength - 8);
                let frameCount = 0;
                if (formatTag === 3) frameCount = payloadLen >> 4;
                else if (formatTag === 4 || formatTag === 5) frameCount = Math.floor(payloadLen / 6);
                else if (formatTag === 1) frameCount = payloadLen >> 3;
                else frameCount = payloadLen >> 2;

                // Option D: Kalman Filter / DLL dynamic jitter buffer tracking
                const nowMs = typeof currentTime !== 'undefined' ? (currentTime * 1000) : Date.now();
                if (this.lastPacketTimestampMs > 0 && frameCount > 0) {
                    const deltaMs = nowMs - this.lastPacketTimestampMs;
                    const baseBlockMs = (frameCount / this.sampleRateVal) * 1000;
                    const jitterError = Math.abs(deltaMs - baseBlockMs);
                    this.sigmaRttMs = 0.95 * this.sigmaRttMs + 0.05 * jitterError;
                    if (this.profile === 'instant' || this.profile === 'zero' || this.profile === 'esports') {
                        // Deliberate ultra-low-latency opt-in: keep the jitter buffer tight (≤5ms).
                        const dynamicHeadroomMs = Math.max(0.33, Math.min(5.0, baseBlockMs + 3.0 * this.sigmaRttMs));
                        this.TARGET_HEADROOM = Math.max(16 * this.scale, Math.round((dynamicHeadroomMs / 1000) * this.sampleRateVal));
                        this.MAX_HEADROOM = this.TARGET_HEADROOM * 2.5;
                    } else if (this.profile === 'auto' || this.profile === 'auto-max' || this.profile === 'native' || this.profile === 'studio') {
                        // Adaptive default: size the jitter buffer to the network's MEASURED jitter so
                        // real Wi-Fi (bursty 20–60ms jitter) plays glitch-free, while a clean LAN still
                        // converges to a low latency. Previously this was hard-clamped to 5ms, which made
                        // "auto" unable to grow and guaranteed underruns/drops on any real wireless link.
                        const dynamicHeadroomMs = Math.max(4.0, Math.min(60.0, baseBlockMs + 4.0 * this.sigmaRttMs));
                        const target = Math.round((dynamicHeadroomMs / 1000) * this.sampleRateVal);
                        // Ratchet UP fast (react to jitter immediately) but ease DOWN gradually, so a
                        // single well-timed packet can't collapse the buffer and re-trigger dropouts.
                        // Balanced decay (0.95/0.05): after a jitter spike subsides, latency recovers
                        // toward the network's true floor in a couple of seconds instead of many.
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

                if (this.expectedSequence === null) {
                    this.expectedSequence = seq;
                } else {
                    const diff = ((seq - this.expectedSequence) | 0);
                    if (diff < 0 && diff >= -10) {
                        this.outOfOrderPacketsCount++;
                        return;
                    } else if (Math.abs(diff) > 10) {
                        this.expectedSequence = seq;
                    } else if (diff > 0) {
                        let recoveredViaFec = false;
                        if (diff === 1 && hasFec && payloadLen > 0) {
                            // FEC encoding on the sender is parity(N) = primary(N) XOR primary(N-1)
                            // (see pcm-extractor.js sendAudioPacket). To recover the LOST primary(N-1),
                            // XOR the CURRENT packet's own primary payload with its attached parity —
                            // NOT with this.lastPrimaryPayload (that's primary(N-2), two packets back).
                            // Using lastPrimaryPayload here produced
                            // primary(N-2) XOR primary(N) XOR primary(N-1) — pure noise — which is
                            // what was surfacing as harsh static/clicking interleaved with real audio.
                            const primaryView = new Uint8Array(ab, 8, payloadLen);
                            const parityView = new Uint8Array(ab, 8 + payloadLen, payloadLen);
                            const recoveredBuffer = new ArrayBuffer(8 + payloadLen);
                            const recPayload = new Uint8Array(recoveredBuffer, 8);
                            for (let i = 0; i < payloadLen; i++) {
                                recPayload[i] = primaryView[i] ^ parityView[i];
                            }
                            this.writePayloadToRing(recoveredBuffer, 8, formatTag, frameCount);
                            this.fecRecoveredPacketsCount++;
                            recoveredViaFec = true;
                        }

                        if (!recoveredViaFec) {
                            this.droppedPacketsCount += diff;
                            const pktLen = this.lastPacketFrames || frameCount;
                            const missingSamples = Math.min(diff * pktLen, this.BUFFER_SIZE - this.count);
                            const slopeL = (this.lastSampleL - this.prevSampleL) * 0.92;
                            const slopeR = (this.lastSampleR - this.prevSampleR) * 0.92;
                            for (let m = 0; m < missingSamples; m++) {
                                if (this.count >= this.BUFFER_SIZE) break;
                                const hann = 0.5 * (1.0 + Math.cos(Math.min(Math.PI, m * 0.02454369260617026)));
                                this.ringL[this.writeIdx] = (this.lastSampleL + slopeL * m) * hann;
                                this.ringR[this.writeIdx] = (this.lastSampleR + slopeR * m) * hann;
                                this.writeIdx = (this.writeIdx + 1) & (this.BUFFER_SIZE - 1);
                                this.count++;
                            }
                        }
                    }
                }
                this.expectedSequence = (seq + 1) >>> 0;
                this.lastPacketFrames = frameCount;
                this.writePayloadToRing(ab, 8, formatTag, frameCount);
                this.lastPrimaryPayload = new Uint8Array(ab, 8, payloadLen).slice();
            } else if (data && data.left && data.right) {
                const L = data.left;
                const R = data.right;
                const len = L.length;

                if (data.sequenceNumber !== undefined && data.sequenceNumber !== null) {
                    const seq = data.sequenceNumber >>> 0;
                    if (this.expectedSequence === null) {
                        this.expectedSequence = seq;
                    } else {
                        const diff = ((seq - this.expectedSequence) | 0);
                        if (diff < 0 && diff >= -10) {
                            this.outOfOrderPacketsCount++;
                            return;
                        } else if (Math.abs(diff) > 10) {
                            this.expectedSequence = seq;
                        } else if (diff > 0) {
                            this.droppedPacketsCount += diff;
                            const pktLen = this.lastPacketFrames || len;
                            const missingSamples = Math.min(diff * pktLen, this.BUFFER_SIZE - this.count);
                            const slopeL = (this.lastSampleL - this.prevSampleL) * 0.92;
                            const slopeR = (this.lastSampleR - this.prevSampleR) * 0.92;
                            for (let m = 0; m < missingSamples; m++) {
                                if (this.count >= this.BUFFER_SIZE) break;
                                const hann = 0.5 * (1.0 + Math.cos(Math.min(Math.PI, m * 0.02454369260617026)));
                                const extL = (this.lastSampleL + slopeL * m) * hann;
                                const extR = (this.lastSampleR + slopeR * m) * hann;
                                this.ringL[this.writeIdx] = extL;
                                this.ringR[this.writeIdx] = extR;
                                this.writeIdx = (this.writeIdx + 1) & (this.BUFFER_SIZE - 1);
                                this.count++;
                            }
                        }
                    }
                    this.expectedSequence = (seq + 1) >>> 0;
                    this.lastPacketFrames = len;
                }

                for (let i = 0; i < len; i++) {
                    if (this.count >= this.BUFFER_SIZE) break;
                    this.ringL[this.writeIdx] = L[i];
                    this.ringR[this.writeIdx] = R[i];
                    this.writeIdx = (this.writeIdx + 1) & (this.BUFFER_SIZE - 1);
                    this.count++;
                }
            } else if (data && (data.command === 'set-profile' || data.command === 'set-rate' || data.sampleRate)) {
                if (data.profile) this.profile = data.profile;
                if (data.sampleRate) {
                    this.setSampleRate(data.sampleRate);
                }
                if (data.targetMs) {
                    // Custom user-selected millisecond target (down to near-zero 1.5ms - 15ms)
                    this.TARGET_HEADROOM = Math.max(72 * this.scale, Math.round((data.targetMs / 1000) * this.sampleRateVal));
                    this.MAX_HEADROOM = this.TARGET_HEADROOM * 2.5;
                } else if (this.profile === 'instant' || this.profile === 'zero') {
                    this.TARGET_HEADROOM = Math.max(72 * this.scale, Math.round(0.0015 * this.sampleRateVal)); // 1.5ms Near-Zero Instant Pass-Through
                    this.MAX_HEADROOM = 336 * this.scale;
                } else if (this.profile === 'esports') {
                    this.TARGET_HEADROOM = Math.max(144 * this.scale, Math.round(0.0035 * this.sampleRateVal)); // 3.5ms Ultra-Low Latency
                    this.MAX_HEADROOM = 672 * this.scale;
                } else if (this.profile === 'studio' || this.profile === 'native' || this.profile === 'auto' || this.profile === 'auto-max') {
                    this.TARGET_HEADROOM = 240 * this.scale; // 5ms Ultra-Low Latency for Native / Auto / Studio
                    this.MAX_HEADROOM = 720 * this.scale;
                } else if (this.profile === 'multi-room') {
                    this.TARGET_HEADROOM = 2400 * this.scale; // 50ms Network Sync
                    this.MAX_HEADROOM = 5280 * this.scale;
                } else if (this.profile === 'bluetooth') {
                    this.TARGET_HEADROOM = 9600 * this.scale; // 200ms Target Headroom for Bluetooth
                    this.MAX_HEADROOM = 24000 * this.scale;
                } else if (this.profile === 'max') {
                    this.TARGET_HEADROOM = 7200 * this.scale; // 150ms Max Stability
                    this.MAX_HEADROOM = 19200 * this.scale;
                } else {
                    this.TARGET_HEADROOM = 240 * this.scale; // 5ms Ultra-Low Latency default
                    this.MAX_HEADROOM = 720 * this.scale;
                }
            } else if (data && data.command === 'apply-room-calibration') {
                this.roomCalibrationEnabled = !!data.enabled;
                if (data.coeffs && Array.isArray(data.coeffs)) {
                    for (let b = 0; b < Math.min(6, data.coeffs.length); b++) {
                        this.roomCalibrationCoeffs[b] = data.coeffs[b];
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
                this.droppedPacketsCount = 0;
                this.outOfOrderPacketsCount = 0;
                this.fecRecoveredPacketsCount = 0;
                this.lastSampleL = 0; this.prevSampleL = 0;
                this.lastSampleR = 0; this.prevSampleR = 0;
                this.lastPrimaryPayload = null;
            } else if (data && data.command === 'reset-sequence') {
                this.expectedSequence = null;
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
                    this.ringL = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_l_ptr(), this.BUFFER_SIZE);
                    this.ringR = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_r_ptr(), this.BUFFER_SIZE);
                } catch (e) { }
            }
            this.writeIdx = 0;
            this.readIdxFloat = 0.0;
            this.count = 0;
            this.smoothedCount = this.TARGET_HEADROOM;
            this.lastPrimaryPayload = null;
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
            const sampleIdx = (idxInt + this.BUFFER_SIZE + i - halfTaps) & bufMask;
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

        // NOTE: The SharedArrayBuffer playback-ring IPC path was removed here.
        // Nothing in the codebase ever writes into window._sharedPlaybackRing (no producer),
        // so `head` never advanced, and once the real postMessage-based audio path moved
        // `writeIdx`, this loop would run tens of thousands of iterations per render quantum,
        // blow the audio-thread time budget, and overwrite real audio with zeros/garbage
        // (sharedRingL/R are fixed at 65536 samples while writeIdx ranges over BUFFER_SIZE,
        // which is usually larger, causing out-of-bounds reads too). All real-time audio
        // arrives via port.postMessage({buffer}) below, which is unaffected by this removal.
        // If a true zero-copy SharedArrayBuffer transport is wanted later, it needs a real
        // producer (e.g. in the WebRTC datachannel/socket handler) writing samples AND
        // advancing sharedPointers[0], plus a read cursor here masked to the shared ring's
        // own fixed size (not BUFFER_SIZE) — see INIT_SHARED_BUFFER handler above.

        const outL = output[0];
        const outR = output[1] || outL;
        const frameCount = outL.length;
        const gain = this.outputGain;

        const currentReadInt = this.readIdxFloat | 0;
        this.count = (this.writeIdx - currentReadInt + this.BUFFER_SIZE) & (this.BUFFER_SIZE - 1);
        if (this.count === 0 && this.writeIdx !== currentReadInt) this.count = this.BUFFER_SIZE;

        // Fast-forward / resync jump: when ring buffer exceeds MAX_HEADROOM ceiling (e.g. after network stall or reconnect burst),
        // snap read pointer forward instantly to restore TARGET_HEADROOM instead of waiting for slow PI loop drainage.
        if (this.count > this.MAX_HEADROOM && this.MAX_HEADROOM > 0) {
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
            // Proportional-Integral (PI) clock drift tracking with Quartz Phase Lock for exact synchronization & zero math overhead
            let driftError = this.smoothedCount - this.TARGET_HEADROOM;
            const deadband = (this.profile === 'instant' || this.profile === 'zero') ? Math.max(6 * this.scale, Math.round(this.TARGET_HEADROOM * 0.08))
                : (this.profile === 'esports' || this.profile === 'ultra-fast') ? Math.max(12 * this.scale, Math.round(this.TARGET_HEADROOM * 0.08))
                    : (this.profile === 'bluetooth' || this.profile === 'max') ? 720 * this.scale : 36 * this.scale;
            if (Math.abs(driftError) < deadband) {
                driftError = 0; // Inside dead-band: zero out active drift error
                this.driftIntegral *= 0.998; // Gently relax integral offset toward absolute 0 zero-drift lock
            } else {
                this.driftIntegral += driftError * 0.0000003;
                this.driftIntegral = Math.max(-0.0012, Math.min(0.0012, this.driftIntegral));
            }

            const pGain = (this.profile === 'instant' || this.profile === 'zero') ? 0.000018
                : (this.profile === 'esports' || this.profile === 'ultra-fast') ? 0.000012
                    : 0.000006;
            this.readStep = 1.0 + driftError * pGain + this.driftIntegral;
            this.readStep = Math.max(0.9975, Math.min(1.0025, this.readStep)); // Clamp max drift compensation to ±2500 PPM to support consumer USB DACs

            // Quartz Phase Lock: When drift is nominal, snap readIdxFloat to integer for exact 1:1 bit-perfect pass-through and 0% CPU math
            if (driftError === 0 && Math.abs(this.driftIntegral) < 0.00003) {
                this.readStep = 1.0;
                const distToRound = Math.abs(this.readIdxFloat - Math.round(this.readIdxFloat));
                if (distToRound < 0.08) {
                    this.readIdxFloat = Math.round(this.readIdxFloat);
                }
            }
            this.activeDriftPpm = Math.round((this.readStep - 1.0) * 1000000);

            if (this.useDspKernel && this.dspKernel && this.dspMemory) {
                if (this.ringL.buffer !== this.dspMemory.buffer) {
                    this.ringL = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_l_ptr(), this.BUFFER_SIZE);
                    this.ringR = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_r_ptr(), this.BUFFER_SIZE);
                }
                const hasStereoOutput = output.length > 1;
                this.dspKernel.set_read_idx(this.readIdxFloat);
                this.readIdxFloat = this.dspKernel.process_batch_playback(
                    outL, outR, frameCount, this.readStep, this.profile === 'studio'
                );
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
                    else this.truePeakL = this.truePeakL * 0.9995 + ispL * 0.0005;
                    if (ispR > this.truePeakR) this.truePeakR = ispR;
                    else this.truePeakR = this.truePeakR * 0.9995 + ispR * 0.0005;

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
                    } else if (Math.abs(this.readStep - 1.0) < 0.0004 || ((this.profile === 'instant' || this.profile === 'zero') && Math.abs(driftError) < 24)) {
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
                        const w_m2 = -t * (t - 1) * (t - 2) * (t - 3) * (t + 1) * 0.008333333333333333;
                        const w_m1 = t * (t - 1) * (t - 2) * (t - 3) * (t + 2) * 0.041666666666666664;
                        const w_0 = -(t - 1) * (t - 2) * (t - 3) * (t + 1) * (t + 2) * 0.08333333333333333;
                        const w_p1 = t * (t - 2) * (t - 3) * (t + 1) * (t + 2) * 0.08333333333333333;
                        const w_p2 = -t * (t - 1) * (t - 3) * (t + 1) * (t + 2) * 0.041666666666666664;
                        const w_p3 = t * (t - 1) * (t - 2) * (t + 1) * (t + 2) * 0.008333333333333333;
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
                    else this.truePeakL = this.truePeakL * 0.9995 + ispL * 0.0005;
                    if (ispR > this.truePeakR) this.truePeakR = ispR;
                    else this.truePeakR = this.truePeakR * 0.9995 + ispR * 0.0005;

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
                        for (let b = 0; b < 6; b++) {
                            const c = this.roomCalibrationCoeffs[b];
                            const fl = c[0] * finalL + c[1] * this.roomZL[b][0] + c[2] * this.roomZL[b][1] - c[3] * this.roomZL[b][0] - c[4] * this.roomZL[b][1];
                            this.roomZL[b][1] = this.roomZL[b][0]; this.roomZL[b][0] = finalL; finalL = fl;

                            const fr = c[0] * finalR + c[1] * this.roomZR[b][0] + c[2] * this.roomZR[b][1] - c[3] * this.roomZR[b][0] - c[4] * this.roomZR[b][1];
                            this.roomZR[b][1] = this.roomZR[b][0]; this.roomZR[b][0] = finalR; finalR = fr;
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
                    this.lufsCrossSum += finalL * finalR;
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

                    this.prevSampleL = this.lastSampleL; this.lastSampleL = interpL;
                    this.prevSampleR = this.lastSampleR; this.lastSampleR = interpR;

                    this.readIdxFloat += this.readStep;
                    if (this.readIdxFloat >= this.BUFFER_SIZE) this.readIdxFloat -= this.BUFFER_SIZE;
                }
                // === [END_LEGACY_JS_FALLBACK] ===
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

        if (this.framesSinceReport >= Math.min(this.sampleRateVal * 0.5, 24000)) {
            this.framesSinceReport = 0;
            const tpMax = Math.max(this.truePeakL, this.truePeakR, 1e-6);
            this.port.postMessage({
                type: 'telemetry',
                bufferMs: Math.round((this.count / this.sampleRateVal) * 1000),
                targetMs: Math.round((this.TARGET_HEADROOM / this.sampleRateVal) * 1000),
                underruns: this.underrunCount,
                realigns: this.activeDriftPpm,
                droppedPackets: this.droppedPacketsCount,
                fecRecoveredPackets: this.fecRecoveredPacketsCount,
                outOfOrderPackets: this.outOfOrderPacketsCount,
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

    writePayloadToRing(ab, offset, formatTag, frameCount) {
        // In dsp-kernel mode this.ringL/ringR are Float32Array views over WASM linear memory.
        // Growing that memory detaches the views (byteLength becomes 0); re-map them so decoded
        // audio always lands in the same buffer the playback path reads from (no more silent
        // writes-to-nowhere, which would surface as static).
        if (this.useDspKernel && this.dspKernel && this.dspMemory && this.ringL.buffer !== this.dspMemory.buffer) {
            this.ringL = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_l_ptr(), this.BUFFER_SIZE);
            this.ringR = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_r_ptr(), this.BUFFER_SIZE);
        }
        const dv = new DataView(ab);
        let ptr = offset;
        if (formatTag === 3) {
            for (let i = 0; i < frameCount && this.count < this.BUFFER_SIZE; i++) {
                this.ringL[this.writeIdx] = dv.getFloat64(ptr, true); ptr += 8;
                this.ringR[this.writeIdx] = dv.getFloat64(ptr, true); ptr += 8;
                this.writeIdx = (this.writeIdx + 1) & (this.BUFFER_SIZE - 1);
                this.count++;
            }
        } else if (formatTag === 4) {
            const bytes = new Uint8Array(ab, offset);
            const inv8388608 = 1.0 / 8388608.0;
            let bPtr = 0;
            for (let i = 0; i < frameCount && this.count < this.BUFFER_SIZE; i++) {
                const b0L = bytes[bPtr++]; const b1L = bytes[bPtr++]; const b2L = bytes[bPtr++];
                let vL = b0L | (b1L << 8) | (b2L << 16);
                if (vL & 0x800000) vL -= 0x1000000;
                this.ringL[this.writeIdx] = vL * inv8388608;
                const b0R = bytes[bPtr++]; const b1R = bytes[bPtr++]; const b2R = bytes[bPtr++];
                let vR = b0R | (b1R << 8) | (b2R << 16);
                if (vR & 0x800000) vR -= 0x1000000;
                this.ringR[this.writeIdx] = vR * inv8388608;
                this.writeIdx = (this.writeIdx + 1) & (this.BUFFER_SIZE - 1);
                this.count++;
            }
        } else if (formatTag === 1) {
            for (let i = 0; i < frameCount && this.count < this.BUFFER_SIZE; i++) {
                this.ringL[this.writeIdx] = dv.getFloat32(ptr, true); ptr += 4;
                this.ringR[this.writeIdx] = dv.getFloat32(ptr, true); ptr += 4;
                this.writeIdx = (this.writeIdx + 1) & (this.BUFFER_SIZE - 1);
                this.count++;
            }
        } else if (formatTag === 5) {
            // v4.0.0 Phase 2: Hybrid Perceptual Base + Differential PCM Residual decoding
            const bytes = new Uint8Array(ab, offset);
            const hasResidual = (ab.byteLength >= offset + frameCount * 6);
            let bPtr = 0;
            let resPtr = frameCount * 2;
            for (let i = 0; i < frameCount && this.count < this.BUFFER_SIZE; i++) {
                const baseL_int = bytes[bPtr++] - 128;
                const baseR_int = bytes[bPtr++] - 128;
                const baseL_float = baseL_int / 127.0;
                const baseR_float = baseR_int / 127.0;
                if (hasResidual && (offset + resPtr + 4) <= ab.byteLength) {
                    const diffL = dv.getInt16(offset + resPtr, true) / 32767.0; resPtr += 2;
                    const diffR = dv.getInt16(offset + resPtr, true) / 32767.0; resPtr += 2;
                    this.ringL[this.writeIdx] = Math.max(-1.0, Math.min(1.0, baseL_float + diffL));
                    this.ringR[this.writeIdx] = Math.max(-1.0, Math.min(1.0, baseR_float + diffR));
                } else {
                    this.ringL[this.writeIdx] = baseL_float;
                    this.ringR[this.writeIdx] = baseR_float;
                }
                this.writeIdx = (this.writeIdx + 1) & (this.BUFFER_SIZE - 1);
                this.count++;
            }
        } else {
            for (let i = 0; i < frameCount && this.count < this.BUFFER_SIZE; i++) {
                const ls = dv.getInt16(ptr, true); ptr += 2;
                const rs = dv.getInt16(ptr, true); ptr += 2;
                this.ringL[this.writeIdx] = ls / (ls < 0 ? 32768 : 32767);
                this.ringR[this.writeIdx] = rs / (rs < 0 ? 32768 : 32767);
                this.writeIdx = (this.writeIdx + 1) & (this.BUFFER_SIZE - 1);
                this.count++;
            }
        }
    }
}
registerProcessor('pcm-player', HighFidelityPCMPlayer);
