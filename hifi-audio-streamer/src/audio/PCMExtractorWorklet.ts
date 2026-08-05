// @ts-nocheck
import './worklet-polyfills.js';
import { initSync, DspKernel, EbuR128LoudnessMeter, SpectralDenoiser, AudioCrypto } from './dsp-kernel.js';
class HighFidelityPCMExtractor extends AudioWorkletProcessor {
    constructor(options) {
        super();
        const opts = (options && options.processorOptions) ? options.processorOptions : {};
        this.mode = opts.mode || 'float32'; // 'float64', 'float32', 'int24', or 'int16'
        this.sampleRateVal = typeof sampleRate !== 'undefined' ? sampleRate : (opts.sampleRate || 48000);
        this.sampleRateCode = Math.round(this.sampleRateVal);
        this.sequenceNumber = 0 >>> 0;
        this.profile = opts.profile || 'normal';
        this.fecEnabled = opts.fecEnabled === true;
        this.adaptiveFecLevel = 1;
        this.fec_target_redundancy = 1;
        this.fec_interleave_depth = 1;
        this.burstLossRate = 0.0;
        this.bandwidthEstimate = 10000000;

        // AQ1/Latency: Dynamic BATCH_SIZE — initialize immediately from profile or batchSize option if passed
        const targetFrames = opts.batchSize ? opts.batchSize : ((this.profile === 'instant' || this.profile === 'zero') ? 24 : (this.profile === 'esports' || this.profile === 'ultra-fast') ? 48 : 60);
        this.BATCH_SIZE = Math.max(24, Math.round((this.sampleRateVal / 48000) * targetFrames));
        this.bufferL = new Float32Array(this.BATCH_SIZE);
        this.bufferR = new Float32Array(this.BATCH_SIZE);
        this.bufferIndex = 0;

        // SQ1: DC Blocking filter states (1st-order high-pass at ~5Hz for integer quantization modes)
        this.dcX_L = 0; this.dcY_L = 0;
        this.dcX_R = 0; this.dcY_R = 0;
        this.DC_COEFF = 0.99975;

        // SQ2/SQ3: 4th-Order Psychoacoustic Noise Shaping error feedback states for quantization
        this.errorL_1 = 0; this.errorL_2 = 0; this.errorL_3 = 0; this.errorL_4 = 0;
        this.errorR_1 = 0; this.errorR_2 = 0; this.errorR_3 = 0; this.errorR_4 = 0;
        this.lcgState = 0x12345678;
        this.prevRawPayload1 = null;
        this.prevRawPayload2 = null;

        // Option D: Lock-Free SharedArrayBuffer zero-copy IPC with Cache-Aligned indices
        this.sharedBuffer = null;
        this.sharedPointers = null;
        this.sharedPayload = null;
        this.idxWriteHead = 0;
        this.idxReadTail = 1;
        this.idxSeqNum = 2;
        this.idxByteLen = 3;

        // SQ: The spectral denoiser is a noise gate meant ONLY for microphone capture.
        // It must NEVER run on the lossless music/system-audio path — below its threshold it
        // crushes reverb tails, ambience, and low-level detail. Default OFF; a 'set-denoise'
        // message (mic mode) is the only way to enable it.
        this.denoiseEnabled = opts.denoise === true;

        this.port.onmessage = (event) => {
            if (event.data && event.data.command === 'init-dsp-kernel' && event.data.wasmBytes) {
                try {
                    const wasm = initSync({ module: event.data.wasmBytes });
                    // FIX(H4): Use BATCH_SIZE (not the undefined BUFFER_SIZE) for both
                    // the DspKernel ring capacity and the bufferL/bufferR view lengths.
                    // Using BUFFER_SIZE fell back to || 65536 and created a 2MB ring for
                    // a batch-capture worklet that only needs BATCH_SIZE frames.
                    this.dspKernel = new DspKernel(this.BATCH_SIZE);
                    this.dspLoudness = new EbuR128LoudnessMeter();
                    this.dspDenoiser = new SpectralDenoiser();
                    this.dspMemory = wasm.memory;
                    this.bufferL = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_l_ptr(), this.BATCH_SIZE);
                    this.bufferR = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_r_ptr(), this.BATCH_SIZE);
                    this.useDspKernel = true;
                } catch (e) {
                    console.error('dsp-kernel init failed in extractor:', e);
                    this.useDspKernel = false;
                }
                return;
            }
            if (event.data && event.data.command === 'set-e2ee-key' && event.data.key) {
                if (typeof AudioCrypto !== 'undefined' && this.useDspKernel) {
                    try {
                        const hexStr = event.data.key;
                        // FIX(H3): guard against null return from match() (empty or malformed key)
                        const matches = hexStr.match(/.{1,2}/g);
                        if (!matches || matches.length !== 32) {
                            console.error('Invalid E2EE key length: expected 32 hex bytes, got', matches ? matches.length : 0);
                        } else {
                            const bytes = new Uint8Array(matches.map(byte => parseInt(byte, 16)));
                            if (this.crypto) { this.crypto.free(); }
                            this.crypto = AudioCrypto.from_key(bytes);
                        }
                    } catch (e) {
                        console.error('Failed to init AudioCrypto in extractor:', e);
                    }
                }
                return;
            }
            if (event.data && event.data.type === 'INIT_SHARED_BUFFER' && event.data.sharedBuffer) {
                this.sharedBuffer = event.data.sharedBuffer;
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
            if (event.data && (event.data.command === 'network-stats' || typeof event.data.burstLossRate !== 'undefined' || typeof event.data.rtt !== 'undefined' || typeof event.data.jitter !== 'undefined' || event.data.stats)) {
                const stats = event.data.stats || event.data;
                if (typeof stats.burstLossRate !== 'undefined') {
                    this.burstLossRate = parseFloat(stats.burstLossRate) || 0.0;
                    this.adaptiveFecLevel = this.burstLossRate > 0.02 ? 2 : 1;
                    if (this.burstLossRate > 0.01 && !this.fecEnabled) {
                        this.fecEnabled = true;
                    }
                }
                const loss = parseFloat(stats.burstLossRate || stats.lossRate) || this.burstLossRate || 0.0;
                const jitter = parseFloat(stats.jitter) || 0.0;
                this.fec_target_redundancy = Math.min(4, Math.max(1, Math.ceil(loss * 10) + (loss > 0.05 ? 1 : 0)));
                this.fec_interleave_depth = Math.min(8, Math.max(1, Math.round(jitter / 2)));
            }
            if (event.data && typeof event.data.bandwidthEstimate !== 'undefined') {
                this.bandwidthEstimate = event.data.bandwidthEstimate;
            }
            if (event.data && typeof event.data.fecEnabled !== 'undefined') {
                this.fecEnabled = event.data.fecEnabled === true;
            }
            if (event.data && typeof event.data.denoise !== 'undefined') {
                this.denoiseEnabled = event.data.denoise === true;
            }
            if (event.data && event.data.mode) {
                this.mode = event.data.mode;
                this._explicitMode = true;
                // Reset noise shaping state on mode switch
                this.errorL_1 = 0; this.errorL_2 = 0; this.errorL_3 = 0; this.errorL_4 = 0;
                this.errorR_1 = 0; this.errorR_2 = 0; this.errorR_3 = 0; this.errorR_4 = 0;
            }
            if (event.data && event.data.profile) {
                this.profile = event.data.profile;
                if ((this.profile === 'native' || this.profile === 'studio') && (!event.data.mode && !this._explicitMode)) {
                    this.mode = 'float32';
                }
            }
            if (event.data && (event.data.sampleRate || event.data.profile || event.data.batchSize || event.data.mode)) {
                if (event.data.sampleRate) {
                    this.sampleRateVal = event.data.sampleRate;
                    this.sampleRateCode = Math.round(this.sampleRateVal);
                }
                const isInstant = this.profile === 'instant' || this.profile === 'zero';
                const isEsports = isInstant || this.profile === 'esports' || this.profile === 'ultra-fast';
                const isFastOrFloat = isEsports || this.mode === 'float32' || this.profile === 'auto-max' || this.profile === 'native' || this.profile === 'auto' || this.mode === 'int16';
                const targetFrames = event.data.batchSize ? event.data.batchSize : (isInstant ? 24 : isEsports ? 48 : isFastOrFloat ? 60 : 120);
                const newBatchSize = Math.max(24, Math.round((this.sampleRateVal / 48000) * targetFrames));
                if (newBatchSize !== this.BATCH_SIZE) {
                    this.BATCH_SIZE = newBatchSize;
                    this.bufferL = new Float32Array(this.BATCH_SIZE);
                    this.bufferR = new Float32Array(this.BATCH_SIZE);
                    this.bufferIndex = 0;
                    // FIX(L1): was `this.prevRawPayload = null` (undefined property)
                    // which left prevRawPayload1/2 stale, causing XOR parity corruption
                    // when the batch size changes but lengths happen to match.
                    this.prevRawPayload1 = null;
                    this.prevRawPayload2 = null;
                    if (this.useDspKernel && this.dspKernel) {
                        try { this.dspKernel.free(); } catch(e) {}
                        this.dspKernel = new DspKernel(this.BATCH_SIZE);
                        if (this.dspMemory) {
                            this.bufferL = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_l_ptr(), this.BATCH_SIZE);
                            this.bufferR = new Float32Array(this.dspMemory.buffer, this.dspKernel.get_ring_r_ptr(), this.BATCH_SIZE);
                        }
                    }
                }
            }
            if (event.data && event.data.command === 'inject-pcm' && event.data.buffer) {
                const ab = event.data.buffer;
                if (ab.byteLength >= 8 && ab.byteLength % 4 === 0) {
                    const sampleCount = ab.byteLength / 4 / 2;
                    const floats = new Float32Array(ab);
                    for (let i = 0; i < sampleCount; i++) {
                        let sL = floats[i];
                        let sR = floats[sampleCount + i];
                        
                        this.refreshRingViews();
                        
                        this.bufferL[this.bufferIndex] = sL;
                        this.bufferR[this.bufferIndex] = sR;
                        this.bufferIndex++;
                        
                        if (this.bufferIndex >= this.BATCH_SIZE) {
                            if (this.useDspKernel) {
                                this.dspKernel.set_write_idx(0);
                                this.dspKernel.process_batch_capture(this.BATCH_SIZE, true);
                            }
                            this.flushBuffer();
                            this.bufferIndex = 0;
                        }
                    }
                }
            }
        };
    }

    refreshRingViews(force = false) {
        if (!this.useDspKernel && !force) return false;
        if (!this.dspKernel || !this.dspMemory) return false;
        const buffer = this.dspMemory.buffer;
        const stale = force
            || !this.bufferL || this.bufferL.buffer !== buffer || this.bufferL.buffer.byteLength === 0
            || this.bufferL.length !== this.BATCH_SIZE;
        if (!stale) return false;
        this.bufferL = new Float32Array(buffer, this.dspKernel.get_ring_l_ptr(), this.BATCH_SIZE);
        this.bufferR = new Float32Array(buffer, this.dspKernel.get_ring_r_ptr(), this.BATCH_SIZE);
        return true;
    }

    nextLCG() {
        this.lcgState = (Math.imul(this.lcgState, 1664525) + 1013904223) | 0;
        return (this.lcgState >>> 9) * 1.1920928955078125e-7; // [0, 1) float
    }

    process(inputs, outputs, parameters) {
        const input = inputs[0];
        if (input && input.length > 0) {
            const leftChannel = input[0];
            const rightChannel = input[1] || input[0]; // Discrete stereo preservation
            const frameCount = leftChannel.length;
            const coeff = this.DC_COEFF;
            const isFloatMode = (this.mode === 'float32' || this.mode === 'float64');

            if (this.useDspKernel && this.dspKernel && this.dspMemory) {
                this.refreshRingViews();
                for (let i = 0; i < frameCount; i++) {
                    let sL = leftChannel[i];
                    let sR = rightChannel[i];
                    // Denoiser is a noise gate/expander meant ONLY for microphone capture. Running it
                    // on the music path crushes reverb tails and low-level detail below ~-66 dBFS, which
                    // destroys the "black background" on lossless audio. Default OFF; opt-in via mic mode.
                    if (this.denoiseEnabled && this.dspDenoiser) {
                        sL = this.dspDenoiser.process_channel(0, sL);
                        sR = this.dspDenoiser.process_channel(1, sR);
                    }
                    if (this.dspLoudness) this.dspLoudness.process_sample(sL, sR);
                    this.bufferL[this.bufferIndex] = sL;
                    this.bufferR[this.bufferIndex] = sR;
                    this.bufferIndex++;
                    if (this.bufferIndex >= this.BATCH_SIZE) {
                        this.dspKernel.set_write_idx(0);
                        this.dspKernel.process_batch_capture(this.BATCH_SIZE, true);
                        this.flushBuffer();
                        this.bufferIndex = 0;
                    }
                }
            } else {
                // === [START_LEGACY_JS_FALLBACK] ===
                for (let i = 0; i < frameCount; i++) {
                    const rawL = leftChannel[i];
                    const rawR = rightChannel[i];
                    let yL, yR;

                    if (isFloatMode) {
                        // 100% Bit-Perfect Native Pass-Through for Float modes without DC blocking filter coloration
                        yL = rawL;
                        yR = rawR;
                    } else {
                        // SQ1: DC Blocking filter (y[n] = x[n] - x[n-1] + R * y[n-1]) for integer quantization modes
                        yL = rawL - this.dcX_L + coeff * this.dcY_L;
                        yR = rawR - this.dcX_R + coeff * this.dcY_R;
                        this.dcX_L = rawL; this.dcY_L = yL;
                        this.dcX_R = rawR; this.dcY_R = yR;
                    }

                    this.bufferL[this.bufferIndex] = yL;
                    this.bufferR[this.bufferIndex] = yR;
                    this.bufferIndex++;

                    if (this.bufferIndex >= this.BATCH_SIZE) {
                        this.flushBuffer();
                        this.bufferIndex = 0;
                    }
                }
                // === [END_LEGACY_JS_FALLBACK] ===
            }
        }
        return true;
    }

    writeHeader(headerView, tag) {
        // Byte 0: format tag (0 = int16, 1 = float32, 2 = reserved/32-bit int, 3 = float64, 4 = int24, bit 7 = FEC attached)
        headerView[0] = tag;
        // Bytes 1-3: sampleRateCode as 24-bit unsigned integer (little-endian)
        headerView[1] = this.sampleRateCode & 0xFF;
        headerView[2] = (this.sampleRateCode >> 8) & 0xFF;
        headerView[3] = (this.sampleRateCode >> 16) & 0xFF;
        // Bytes 4-7: monotonic sequence number as 32-bit unsigned integer (little-endian)
        headerView[4] = this.sequenceNumber & 0xFF;
        headerView[5] = (this.sequenceNumber >> 8) & 0xFF;
        headerView[6] = (this.sequenceNumber >> 16) & 0xFF;
        headerView[7] = (this.sequenceNumber >> 24) & 0xFF;

        this.sequenceNumber = (this.sequenceNumber + 1) >>> 0;
    }

    sendAudioPacket(tag, payloadBytes, writePayloadCallback) {
        const isInstant = this.profile === 'instant' || this.profile === 'zero';
        const isEsports = isInstant || this.profile === 'esports' || this.profile === 'ultra-fast';
        const useFec = isEsports || this.fecEnabled === true || this.adaptiveFecLevel > 1 || this.fec_target_redundancy > 1 || this.burstLossRate > 0.01;
        const hasPrev1 = useFec && this.prevRawPayload1 && this.prevRawPayload1.byteLength === payloadBytes;
        const hasPrev2 = useFec && (this.adaptiveFecLevel > 1 || this.fec_target_redundancy > 1 || this.burstLossRate > 0.01) && this.prevRawPayload2 && this.prevRawPayload2.byteLength === payloadBytes;

        const headerLen = 16; // 8-byte base header + 8-byte 64-bit microsecond PTP origin timestamp
        const totalBytes = headerLen + payloadBytes + (hasPrev1 ? payloadBytes : 0) + (hasPrev2 ? payloadBytes : 0);
        const packetBuffer = new ArrayBuffer(totalBytes);
        const headerView = new Uint8Array(packetBuffer, 0, 8);

        this.writeHeader(headerView, tag | (hasPrev1 ? 0x80 : 0) | (hasPrev2 ? 0x40 : 0) | 0x20);

        const timeView = new Float64Array(packetBuffer, 8, 1);
        // FIX(H5): Only embed a PTP origin timestamp when performance.timeOrigin is
        // available. Without it, adding 0 gives a timestamp relative to AudioContext
        // start (not wall clock), which makes receiver-side transit calculation produce
        // wildly wrong values (e.g. 1753000000ms − 15000ms = incorrect).
        if (typeof performance !== 'undefined' && performance.timeOrigin) {
            timeView[0] = (typeof currentTime !== 'undefined' ? currentTime * 1000 : Date.now()) + performance.timeOrigin;
        } else {
            timeView[0] = 0; // 0 signals 'no PTP timestamp'; receiver skips transit calc
        }

        // Write primary payload starting at byte 16
        writePayloadCallback(packetBuffer, 16);

        const primaryView = new Uint8Array(packetBuffer, 16, payloadBytes);
        if (hasPrev1) {
            const parityView1 = new Uint8Array(packetBuffer, 16 + payloadBytes, payloadBytes);
            for (let i = 0; i < payloadBytes; i++) {
                parityView1[i] = primaryView[i] ^ this.prevRawPayload1[i];
            }
        }
        if (hasPrev2) {
            const parityView2 = new Uint8Array(packetBuffer, 16 + (hasPrev1 ? payloadBytes : 0) + payloadBytes, payloadBytes);
            for (let i = 0; i < payloadBytes; i++) {
                parityView2[i] = primaryView[i] ^ this.prevRawPayload2[i];
            }
        }

        // Save current primary payload for next packet's parity (sliding window)
        if (useFec) {
            if (!this.prevRawPayload2 || this.prevRawPayload2.byteLength !== payloadBytes) {
                this.prevRawPayload2 = new Uint8Array(payloadBytes);
            }
            if (this.prevRawPayload1 && this.prevRawPayload1.byteLength === payloadBytes) {
                this.prevRawPayload2.set(this.prevRawPayload1);
            }
            if (!this.prevRawPayload1 || this.prevRawPayload1.byteLength !== payloadBytes) {
                this.prevRawPayload1 = new Uint8Array(payloadBytes);
            }
            this.prevRawPayload1.set(primaryView);
        } else {
            this.prevRawPayload1 = null;
            this.prevRawPayload2 = null;
        }

        // Apply E2EE Encryption if active
        let finalPacketBytes = new Uint8Array(packetBuffer);
        let finalPacketBuffer = packetBuffer;
        if (this.crypto) {
            const encrypted = this.crypto.encrypt_frame(finalPacketBytes);
            if (encrypted) {
                if (this.dspMemory && encrypted.buffer === this.dspMemory.buffer) {
                    finalPacketBytes = new Uint8Array(encrypted);
                } else {
                    finalPacketBytes = encrypted;
                }
                finalPacketBuffer = finalPacketBytes.buffer;
            }
        }

        // Option D: Using Lock-Free SharedArrayBuffer Atomics IPC when active, or transferable ArrayBuffer fallback
        if (this.sharedBuffer && this.sharedPointers && this.sharedPayload) {
            const ringCapacity = this.sharedPayload.length;
            const pktBytes = finalPacketBytes;
            const len = pktBytes.length;
            const writeHead = Atomics.load(this.sharedPointers, this.idxWriteHead);
            const readTail = Atomics.load(this.sharedPointers, this.idxReadTail);
            const freeSpace = ringCapacity - ((writeHead - readTail) >>> 0);
            if (len + 4 <= freeSpace) {
                const prefixBytes = new Uint8Array(4);
                new DataView(prefixBytes.buffer).setUint32(0, len, true);
                
                const offset = (writeHead >>> 0) % ringCapacity;
                if (offset + 4 <= ringCapacity) {
                    this.sharedPayload.set(prefixBytes, offset);
                } else {
                    const firstPart = ringCapacity - offset;
                    this.sharedPayload.set(prefixBytes.subarray(0, firstPart), offset);
                    this.sharedPayload.set(prefixBytes.subarray(firstPart), 0);
                }
                
                const payloadOffset = ((writeHead + 4) >>> 0) % ringCapacity;
                if (payloadOffset + len <= ringCapacity) {
                    this.sharedPayload.set(pktBytes, payloadOffset);
                } else {
                    const firstPart = ringCapacity - payloadOffset;
                    this.sharedPayload.set(pktBytes.subarray(0, firstPart), payloadOffset);
                    this.sharedPayload.set(pktBytes.subarray(firstPart), 0);
                }
                
                Atomics.store(this.sharedPointers, this.idxWriteHead, writeHead + len + 4);
                Atomics.notify(this.sharedPointers, this.idxWriteHead, 1);
            }
        } else {
            this.port.postMessage(finalPacketBuffer, [finalPacketBuffer]);
        }
    }

    flushBuffer() {
        this.refreshRingViews();
        if (this.mode === 'float64') {
            // IEEE 754 64-Bit Double Precision Float
            const payloadBytes = this.BATCH_SIZE * 2 * 8;
            this.sendAudioPacket(3, payloadBytes, (packetBuffer, headerSize) => {
                const float64View = new Float64Array(packetBuffer, headerSize);
                for (let i = 0; i < this.BATCH_SIZE; i++) {
                    float64View[i * 2] = this.bufferL[i];
                    float64View[i * 2 + 1] = this.bufferR[i];
                }
            });
        } else if (this.mode === 'int24') {
            // OPT-3: 24-Bit with WASM TPDF + 2nd-order noise-shaped dithering.
            // batch_dither_int24 processes the entire frame in compiled WebAssembly,
            // eliminating per-sample JS overhead and GC pressure at high sample rates.
            const payloadBytes = this.BATCH_SIZE * 2 * 3;
            this.sendAudioPacket(4, payloadBytes, (packetBuffer, headerSize) => {
                if (this.useDspKernel && this.dspMemory && typeof batch_dither_int24 === 'function') {
                    // Allocate a scratch output region in WASM linear memory.
                    // We write the 24-bit bytes directly into packetBuffer via a DataView.
                    const dstBuf = new Uint8Array(this.BATCH_SIZE * 6);
                    const dstPtr = this.dspKernel.get_ring_l_ptr() + this.BATCH_SIZE * 4 * 2; // scratch after ring
                    const seedLo = this.lcgState >>> 0;
                    const seedHi = (this.lcgState / 0x100000000) >>> 0;
                    const newSeed = batch_dither_int24(
                        this.BATCH_SIZE,
                        this.dspKernel.get_ring_l_ptr(),
                        this.dspKernel.get_ring_r_ptr(),
                        dstPtr, seedLo, seedHi
                    );
                    this.lcgState = Number(newSeed & 0xFFFFFFFFn) | 0;
                    const out = new Uint8Array(this.dspMemory.buffer, dstPtr, this.BATCH_SIZE * 6);
                    new Uint8Array(packetBuffer, headerSize).set(out);
                } else {
                    // JS fallback — keeps working if WASM kernel not yet loaded
                    const payloadView = new Uint8Array(packetBuffer, headerSize);
                    const ditherScale = 1.0 / 8388608.0;
                    let byteOffset = 0;
                    for (let i = 0; i < this.BATCH_SIZE; i++) {
                        const tpdfL = (this.nextLCG() - this.nextLCG()) * ditherScale;
                        const tpdfR = (this.nextLCG() - this.nextLCG()) * ditherScale;
                        let sL = Math.max(-1, Math.min(1, this.bufferL[i] + tpdfL));
                        let sR = Math.max(-1, Math.min(1, this.bufferR[i] + tpdfR));
                        let intL = Math.round(sL * 0x7FFFFF) & 0xFFFFFF;
                        let intR = Math.round(sR * 0x7FFFFF) & 0xFFFFFF;
                        payloadView[byteOffset]     = intL & 0xFF;
                        payloadView[byteOffset + 1] = (intL >> 8) & 0xFF;
                        payloadView[byteOffset + 2] = (intL >> 16) & 0xFF;
                        payloadView[byteOffset + 3] = intR & 0xFF;
                        payloadView[byteOffset + 4] = (intR >> 8) & 0xFF;
                        payloadView[byteOffset + 5] = (intR >> 16) & 0xFF;
                        byteOffset += 6;
                    }
                }
            });
        } else if (this.mode === 'float32') {
            // IEEE 754 32-Bit Float — Native Bit-Perfect
            const payloadBytes = this.BATCH_SIZE * 2 * 4;
            this.sendAudioPacket(1, payloadBytes, (packetBuffer, headerSize) => {
                const float32View = new Float32Array(packetBuffer, headerSize);
                for (let i = 0; i < this.BATCH_SIZE; i++) {
                    float32View[i * 2] = this.bufferL[i];
                    float32View[i * 2 + 1] = this.bufferR[i];
                }
            });
        } else if (this.mode === 'hybrid') {
            // v4.0.0 Phase 2: Split-Layer Perceptual Base + Differential PCM Residual Hybrid Encoding
            const payloadBytes = this.BATCH_SIZE * 2 * 3;
            this.sendAudioPacket(5, payloadBytes, (packetBuffer, headerSize) => {
                const payloadView = new Uint8Array(packetBuffer, headerSize);
                const dv = new DataView(packetBuffer);
                let resPtr = headerSize + this.BATCH_SIZE * 2;
                for (let i = 0; i < this.BATCH_SIZE; i++) {
                    const baseL_int = Math.max(-128, Math.min(127, Math.round(this.bufferL[i] * 127)));
                    const baseR_int = Math.max(-128, Math.min(127, Math.round(this.bufferR[i] * 127)));
                    const baseL_float = baseL_int / 127.0;
                    const baseR_float = baseR_int / 127.0;

                    payloadView[i * 2] = (baseL_int + 128) & 0xFF;
                    payloadView[i * 2 + 1] = (baseR_int + 128) & 0xFF;

                    const diffL = Math.max(-1.0, Math.min(1.0, this.bufferL[i] - baseL_float));
                    const diffR = Math.max(-1.0, Math.min(1.0, this.bufferR[i] - baseR_float));
                    dv.setInt16(resPtr, Math.max(-32768, Math.min(32767, Math.round(diffL * 32767))), true); resPtr += 2;
                    dv.setInt16(resPtr, Math.max(-32768, Math.min(32767, Math.round(diffR * 32767))), true); resPtr += 2;
                }
            });
        } else {
            // OPT-3: 16-Bit with WASM TPDF + 2nd-order E-weighted noise-shaped dithering.
            const payloadBytes = this.BATCH_SIZE * 2 * 2;
            this.sendAudioPacket(0, payloadBytes, (packetBuffer, headerSize) => {
                if (this.useDspKernel && this.dspMemory && typeof batch_dither_int16 === 'function') {
                    const dstPtr = this.dspKernel.get_ring_l_ptr() + this.BATCH_SIZE * 4 * 2;
                    const seedLo = this.lcgState >>> 0;
                    const seedHi = (this.lcgState / 0x100000000) >>> 0;
                    const newSeed = batch_dither_int16(
                        this.BATCH_SIZE,
                        this.dspKernel.get_ring_l_ptr(),
                        this.dspKernel.get_ring_r_ptr(),
                        dstPtr, seedLo, seedHi
                    );
                    this.lcgState = Number(newSeed & 0xFFFFFFFFn) | 0;
                    const out = new Uint8Array(this.dspMemory.buffer, dstPtr, this.BATCH_SIZE * 4);
                    new Uint8Array(packetBuffer, headerSize).set(out);
                } else {
                    // JS fallback
                    const int16View = new Int16Array(packetBuffer, headerSize);
                    const ditherScale = 1.0 / 32768.0;
                    for (let i = 0; i < this.BATCH_SIZE; i++) {
                        const tpdfL = (this.nextLCG() - this.nextLCG()) * ditherScale;
                        const tpdfR = (this.nextLCG() - this.nextLCG()) * ditherScale;
                        const intL = Math.max(-32768, Math.min(32767, Math.round((this.bufferL[i] + tpdfL) * 32767)));
                        const intR = Math.max(-32768, Math.min(32767, Math.round((this.bufferR[i] + tpdfR) * 32767)));
                        int16View[i * 2]     = intL;
                        int16View[i * 2 + 1] = intR;
                    }
                }
            });
        }
    }
}
registerProcessor('pcm-extractor', HighFidelityPCMExtractor);