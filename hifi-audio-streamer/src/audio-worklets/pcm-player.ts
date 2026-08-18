// @ts-nocheck
import './worklet-polyfills';
import { initSync, FatKernel } from '../dsp/dsp-kernel';
import { PathCoordinator } from '../workers/path_coordinator';

class HighFidelityPCMPlayer extends AudioWorkletProcessor {
    constructor() {
        super();
        this.sampleRateVal = typeof sampleRate !== 'undefined' ? sampleRate : 48000;
        this.scale = Math.max(1, Math.round(this.sampleRateVal / 48000));
        this.BUFFER_SIZE = Math.max(65536, Math.pow(2, Math.ceil(Math.log2(this.sampleRateVal * 1.5))));
        
        this.useWasm = false;
        this.fatKernel = null;
        this.dspMemory = null;
        
        // Zero-copy WASM Views
        this.outViewL = null;
        this.outViewR = null;

        // SharedArrayBuffer IPC state
        this.sharedBuffer = null;
        this.sharedPointers = null;
        this.sharedPayload = null;
        this.idxWriteHead = 0;
        this.idxReadTail = 16;

        this.pathCoordinator = new PathCoordinator();
        
        this.profile = 'auto';
        this.TARGET_HEADROOM = 1440 * this.scale; // 30ms at 48kHz — lower default latency
        
        // DLL Tracking State
        this.smoothedCount = this.TARGET_HEADROOM;
        this.framesSinceReport = 0;
        this.framesSinceJitterUpdate = 0;
        
        // Adaptive Jitter State
        this.lastDroppedPackets = 0;
        this.lastOutOfOrder = 0;
        this.baseHeadroom = this.TARGET_HEADROOM;

        // Pre-allocated scratch buffers to avoid GC pressure in audio hot path
        this._prefixScratch = new Uint8Array(4);
        this._prefixView = new DataView(this._prefixScratch.buffer);
        // Largest possible raw payload in our ring buffer (MTU 1500 minus header)
        this._destScratch = new Uint8Array(4096);

        this.port.onmessage = this.handleMessage.bind(this);
    }
    
    refreshViews(force = false) {
        if (!this.useWasm || !this.fatKernel || !this.dspMemory) return false;
        const buffer = this.dspMemory.buffer;
        const ptrL = this.fatKernel.get_output_l_ptr();
        const ptrR = this.fatKernel.get_output_r_ptr();
        
        const stale = force || 
            !this.outViewL || this.outViewL.buffer !== buffer || this.outViewL.byteLength === 0 ||
            this.outViewL.byteOffset !== ptrL || this.outViewR.byteOffset !== ptrR;
            
        if (stale) {
            this.outViewL = new Float32Array(buffer, ptrL, 2048);
            this.outViewR = new Float32Array(buffer, ptrR, 2048);
        }
        return true;
    }

    handleMessage(e) {
        const data = e.data;
        if (!data) return;

        if (data.type === 'init-dsp-kernel' || data.command === 'init-dsp-kernel') {
            if (data.wasmBytes || data.command === 'init-dsp-kernel') {
                try {
                    const wasmModule = initSync(data.wasmBytes);
                    this.dspMemory = wasmModule.memory;
                    this.fatKernel = new FatKernel(this.BUFFER_SIZE);
                    this.useWasm = true;
                    this.refreshViews(true);
                    
                    if (data.cryptoKey) {
                        this.fatKernel.set_crypto_key(data.cryptoKey);
                    }
                    if (data.firEnabled !== undefined) {
                        this.fatKernel.set_fir_enabled(data.firEnabled);
                    }
                } catch (e) {
                    console.error('WASM FatKernel init failed:', e);
                    this.useWasm = false;
                }
            }
        } else if (data.type === 'set-e2ee-key' || data.command === 'set-e2ee-key') {
            if (data.key) {
                this.fatKernel?.set_crypto_key(data.key);
            }
        } else if (data.type === 'sab-handoff' || data.type === 'INIT_SHARED_BUFFER') {
            this.sharedBuffer = data.sharedBuffer;
            this.sharedPointers = new Uint32Array(this.sharedBuffer, 0, 64);
            this.sharedPayload = new Uint8Array(this.sharedBuffer, 256);
        } else if (data.type === 'set-profile' || data.command === 'set-profile') {
            this.profile = data.profile;
            const rates = {
                'audiophile': 48,    // 1ms (Mastering Tier - Zero Jitter)
                'studio': 240,       // 5ms
                'low_latency': 960,  // 20ms
                'standard': 2400,    // 50ms
                'robust': 7200,      // 150ms
                'auto': 1440         // default 30ms — balanced latency vs. stability
            };
            this.TARGET_HEADROOM = (rates[this.profile] || 2400) * this.scale;
            this.baseHeadroom = this.TARGET_HEADROOM;
            if (this.useWasm && this.fatKernel && data.key) {
                this.fatKernel.set_crypto_key(data.key);
            }
        } else if (data.type === 'reset' || data.command === 'reset') {
            this.fatKernel?.reset?.();
        } else if (data.type === 'reset-sequence' || data.command === 'reset-sequence') {
            this.pathCoordinator?.resetSequence?.();
        } else if (data.type === 'room-correction' || data.type === 'fir-correction') {
            if (this.useWasm && this.fatKernel) {
                this.fatKernel.set_fir_enabled(data.enabled || data.firEnabled);
                if (data.tapsL && data.tapsR) {
                    this.fatKernel.set_fir_taps(data.tapsL, data.tapsR);
                }
            }
        } else if (data.type === 'ab' || data.command === 'ab' || data.buffer) {
            // Direct network packet fallback if not using IPC
            const packet = data.ab || data.buffer;
            if (this.useWasm && this.fatKernel && packet) {
                const u8 = new Uint8Array(packet);
                this.fatKernel.push_packet(u8);
            }
        } else if (data.type === 'set-room-sync-offset' || data.command === 'set-room-sync-offset') {
            this.pathCoordinator?.setRoomSyncOffset?.(data.offsetMs || 0);
        } else if (data.type === 'set-clock-offset' || data.command === 'set-clock-offset') {
            this.pathCoordinator?.setClockOffset?.(data.offsetMs || 0, data.rttMs || 0);
        } else if (data.type === 'set-gain' || data.command === 'set-gain') {
            if (this.fatKernel?.set_gain) {
                this.fatKernel.set_gain(data.gain ?? 1.0);
            }
        } else if (data.type === 'ab') {
            // Direct network packet fallback if not using IPC
            if (this.useWasm && this.fatKernel && data.ab) {
                const u8 = new Uint8Array(data.ab);
                this.fatKernel.push_packet(u8);
            }
        }
    }

    drainIPC() {
        if (!this.sharedBuffer || !this.sharedPointers || !this.sharedPayload || !this.useWasm || !this.fatKernel) return;
        const writeHead = Atomics.load(this.sharedPointers, this.idxWriteHead);
        let readTail = Atomics.load(this.sharedPointers, this.idxReadTail);
        const ringCapacity = this.sharedPayload.length;
        const prefix = this._prefixScratch;
        const prefixView = this._prefixView;
        
        while (((writeHead - readTail) >>> 0) >= 4) {
            // Read 4-byte length prefix into pre-allocated scratch (zero-GC)
            const prefixOffset = readTail % ringCapacity;
            if (prefixOffset + 4 <= ringCapacity) {
                prefix.set(this.sharedPayload.subarray(prefixOffset, prefixOffset + 4));
            } else {
                const firstPart = ringCapacity - prefixOffset;
                prefix.set(this.sharedPayload.subarray(prefixOffset, ringCapacity), 0);
                prefix.set(this.sharedPayload.subarray(0, 4 - firstPart), firstPart);
            }
            const len = prefixView.getUint32(0, true);
            
            if (len <= 8 || len > ringCapacity) {
                readTail += (len > ringCapacity ? 4 : len + 4);
                Atomics.store(this.sharedPointers, this.idxReadTail, readTail);
                continue;
            }
            if (((writeHead - readTail) >>> 0) < len + 4) break;
            
            // Copy packet into pre-allocated scratch, resize view if needed
            // Note: Wasm's passArray8ToWasm0 copies the data anyway, so we just
            // need a contiguous slice. Use subarray to avoid new allocation.
            const payloadOffset = (readTail + 4) % ringCapacity;
            let dest;
            if (payloadOffset + len <= ringCapacity) {
                // Zero-copy fast path: slice directly from ring buffer
                dest = this.sharedPayload.subarray(payloadOffset, payloadOffset + len);
            } else {
                // Wrap path: copy into scratch (no heap allocation if scratch is big enough)
                if (this._destScratch.length < len) {
                    this._destScratch = new Uint8Array(len);
                }
                const firstPart = ringCapacity - payloadOffset;
                this._destScratch.set(this.sharedPayload.subarray(payloadOffset, ringCapacity), 0);
                this._destScratch.set(this.sharedPayload.subarray(0, len - firstPart), firstPart);
                dest = this._destScratch.subarray(0, len);
            }
            
            readTail += len + 4;
            Atomics.store(this.sharedPointers, this.idxReadTail, readTail);
            
            // Push directly to Wasm Fat Kernel!
            this.fatKernel.push_packet(dest);
        }
    }

    process(inputs, outputs, parameters) {
        const output = outputs[0];
        if (!output || !output[0]) return true;
        
        this.drainIPC();
        this.refreshViews(false);

        const frameCount = output[0].length;
        const hasStereoOutput = output.length > 1;
        const outL = output[0];
        const outR = hasStereoOutput ? output[1] : output[0];

        if (this.useWasm && this.fatKernel && this.outViewL && this.outViewR) {
            const buffered = this.fatKernel.get_buffered_samples();
            
            // NetEQ: Adaptive Jitter Buffer Tracker
            if (!this.jitterStats) {
                this.jitterStats = { 
                    history: new Float32Array(300),
                    idx: 0,
                    count: 0
                };
            }
            this.jitterStats.history[this.jitterStats.idx] = buffered;
            this.jitterStats.idx = (this.jitterStats.idx + 1) % 300;
            if (this.jitterStats.count < 300) this.jitterStats.count++;
            
            // UDP Packet Loss Adaptive NetEQ Metrics
            const dropped = this.fatKernel.get_dropped_packets();
            const outOfOrder = this.fatKernel.get_out_of_order_packets();
            const lossEvents = (dropped - this.lastDroppedPackets) + (outOfOrder - this.lastOutOfOrder);
            this.lastDroppedPackets = dropped;
            this.lastOutOfOrder = outOfOrder;

            // Increase target headroom quickly on packet loss
            if (lossEvents > 0) {
                // Add 10ms of headroom per loss event, maxing out at 150ms
                this.baseHeadroom = Math.min(this.baseHeadroom + (480 * this.scale * lossEvents), 7200 * this.scale);
            } else {
                // Slowly decay back to profile default if network is healthy
                const defaultHeadroom = (this.profile === 'audiophile') ? (48 * this.scale) : ((this.profile === 'studio') ? (240 * this.scale) : (1440 * this.scale));
                this.baseHeadroom = Math.max(defaultHeadroom, this.baseHeadroom - (1.0 * this.scale));
            }

            this.framesSinceJitterUpdate++;
            
            // Recompute jitter variance every 60 callbacks (~150ms-200ms)
            if (this.framesSinceJitterUpdate >= 60 && this.jitterStats.count > 50) {
                this.framesSinceJitterUpdate = 0;
                let jMin = this.jitterStats.history[0];
                let jMax = this.jitterStats.history[0];
                for (let i = 1; i < this.jitterStats.count; i++) {
                    const val = this.jitterStats.history[i];
                    if (val < jMin) jMin = val;
                    if (val > jMax) jMax = val;
                }
                const jitterVariance = jMax - jMin;
                
                // Adaptive target headroom (NetEQ)
                // Base target + 1.25x the measured jitter variance, bounded by profile limits
                let maxTarget = this.baseHeadroom * 4;
                
                let dynamicTarget = this.baseHeadroom + (jitterVariance * 1.25);
                dynamicTarget = Math.max(this.baseHeadroom, Math.min(dynamicTarget, maxTarget));
                
                // Smoothly adapt the TARGET_HEADROOM to prevent ASRC shock (except in audiophile mode)
                if (this.profile === 'audiophile') {
                    this.TARGET_HEADROOM = this.baseHeadroom; // Strict 1ms target, no drift adaptation
                } else {
                    this.TARGET_HEADROOM = (this.TARGET_HEADROOM * 0.95) + (dynamicTarget * 0.05);
                }
            }
            
            // EWMA: alpha=0.012 — slow enough to ignore UDP burst spikes (~83 callbacks
            // to settle), fast enough to track genuine drift. For low_latency/studio,
            // we use a faster alpha (0.05) to track jitter aggressively.
            let alpha = (this.profile === 'audiophile') ? 1.0 : ((this.profile === 'studio' || this.profile === 'low_latency') ? 0.05 : 0.012);
            this.smoothedCount = (1.0 - alpha) * this.smoothedCount + alpha * buffered;
            
            let ratio = 1.0; // Pll ratio
            const isStudio = this.profile === 'studio' || this.profile === 'audiophile';
            
            // Execute DSP + ASRC + Playback Pull
            this.fatKernel.read_audio_block(frameCount, this.smoothedCount, this.TARGET_HEADROOM, ratio, isStudio);
            
            // Direct register index copy eliminates 3,000 Float32Array view allocations per second
            if (hasStereoOutput) {
                for (let i = 0; i < frameCount; i++) {
                    outL[i] = this.outViewL[i];
                    outR[i] = this.outViewR[i];
                }
            } else {
                for (let i = 0; i < frameCount; i++) {
                    outL[i] = this.outViewL[i];
                }
            }
            
            this.framesSinceReport += frameCount;
            if (this.framesSinceReport >= this.sampleRateVal * 0.5) {
                this.framesSinceReport = 0;
                this.port.postMessage({
                    type: 'telemetry',
                    bufferCount: buffered,
                    readIdxFloat: this.fatKernel.get_read_idx(),
                    readStep: 1.0,
                    smoothedCount: this.smoothedCount,
                    underrunCount: this.fatKernel.get_underruns(),
                    realignCount: 0,
                    tpL: this.fatKernel.get_true_peak_db(),
                    tpR: this.fatKernel.get_true_peak_db(),
                    dropped: this.fatKernel.dropped_packets,
                    recovered: this.fatKernel.recovered_packets,
                    ooo: this.fatKernel.out_of_order_packets,
                    received: this.fatKernel.received_packets
                });
            }
        } else {
            // Silence if Wasm is down
            outL.fill(0);
            if (hasStereoOutput) outR.fill(0);
        }

        return true;
    }
}
registerProcessor('pcm-player', HighFidelityPCMPlayer);
