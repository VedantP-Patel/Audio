import './worklet-polyfills';
import { initSync, FatKernel } from '../dsp/dsp-kernel';
import { PathCoordinator } from '../workers/path_coordinator';
import { DrainBudget } from './drain-budget';

class HighFidelityPCMPlayer extends AudioWorkletProcessor {
    // Declared rather than left implicit. This file carried `// @ts-nocheck`,
    // which meant every one of these fields was `any` and none of the
    // hot-path arithmetic was checked at all — `Atomics.load` on an
    // undeclared `sharedPointers` resolved to the `BigInt64Array` overload,
    // so the ring-pointer subtractions below were typed `bigint` and the
    // `>>> 0` on them was a type error nobody could see. See
    // `audioworklet.d.ts` for the three globals the suppression was actually
    // hiding.
    sampleRateVal: number;
    streamSampleRate: number;
    scale: number;
    BUFFER_SIZE: number;

    useWasm: boolean;
    fatKernel: FatKernel | null;
    dspMemory: WebAssembly.Memory | null;

    outViewL: Float32Array | null;
    outViewR: Float32Array | null;

    sharedBuffer: SharedArrayBuffer | null;
    sharedPointers: Uint32Array | null;
    sharedPayload: Uint8Array | null;
    idxWriteHead: number;
    idxReadTail: number;

    pathCoordinator: PathCoordinator;

    profile: string;
    TARGET_HEADROOM: number;

    smoothedCount: number;
    framesSinceReport: number;
    framesSinceJitterUpdate: number;

    lastDroppedPackets: number;
    lastOutOfOrder: number;
    baseHeadroom: number;
    profileHeadroom: number;
    jitterStats: { history: Float32Array; idx: number; count: number } | null;

    /// Linear output gain from the receiver UI's volume slider.
    ///
    /// The `set-gain` message used to be routed to `this.fatKernel.set_gain`,
    /// which the WASM kernel does not export — the handler was guarded by
    /// `if (this.fatKernel?.set_gain)`, so the volume slider silently did
    /// nothing on the WASM path for every user. Applying it here in the output
    /// copy costs one multiply per sample on data that is already being copied,
    /// and needs no kernel rebuild.
    outputGain: number;

    /// Clock and room-sync offsets reported by the page.
    ///
    /// These were routed to `PathCoordinator`, which has no notion of either.
    /// The worklet has no playout-deadline scheduler to feed them to yet (the
    /// WASM kernel exposes no per-packet playout time), so they are recorded and
    /// surfaced in telemetry rather than dropped: a value that shows up in the
    /// page is a value someone can see is not being acted on.
    clockOffsetMs: number;
    roomSyncOffsetMs: number;

    /// C3/U2 telemetry state.
    ///
    /// `performance` is not guaranteed inside an AudioWorkletGlobalScope on every
    /// engine, so the probe is done once at construction rather than per callback.
    /// `execMsEwma` is smoothed because a single callback that lost the core would
    /// otherwise be reported as sustained DSP load.
    hasPerfClock: boolean;
    execMsEwma: number;
    appliedPpm: number;
    /// Packet counters as of the previous telemetry report, so the QoS epoch is a
    /// delta rather than a session total.
    lastReportReceived: number;
    lastReportDropped: number;

    _prefixScratch: Uint8Array;
    _prefixView: DataView;
    _destScratch: Uint8Array;
    _drain: DrainBudget;

    constructor() {
        super();
        this.sampleRateVal = typeof sampleRate !== 'undefined' ? sampleRate : 48000;
        this.streamSampleRate = 48000;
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
        this.profileHeadroom = this.TARGET_HEADROOM;
        this.jitterStats = null;

        this.outputGain = 1.0;
        this.clockOffsetMs = 0;
        this.roomSyncOffsetMs = 0;

        this.hasPerfClock = typeof performance !== 'undefined' && typeof performance.now === 'function';
        this.execMsEwma = 0;
        this.appliedPpm = 0;
        this.lastReportReceived = 0;
        this.lastReportDropped = 0;

        // Pre-allocated scratch buffers to avoid GC pressure in audio hot path
        this._prefixScratch = new Uint8Array(4);
        this._prefixView = new DataView(this._prefixScratch.buffer);
        // Largest possible raw payload in our ring buffer (MTU 1500 minus header)
        this._destScratch = new Uint8Array(4096);

        // RT-08: bounded packet drain. `drainIPC()` used to loop until the ring
        // was empty, and it runs inside `process()` — a 2.67 ms wall-clock budget
        // for 128 frames at 48 kHz — with an AEAD open, a header parse, an
        // anti-replay check, a jitter-buffer insert and a decode per iteration.
        // The producer is the *main thread*, so the burst size was a function of
        // main-thread scheduling rather than of the network. See `DrainBudget`.
        this._drain = new DrainBudget(8);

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

    _updateStreamRate(packet: Uint8Array) {
        if (packet.byteLength >= 32 && packet[0] === 0x90 && packet[1] === 0x60) {
            const view = new DataView(packet.buffer, packet.byteOffset, packet.byteLength);
            const rate = view.getUint32(28, true);
            if (rate >= 8000 && rate <= 384000 && rate !== this.streamSampleRate) {
                this.streamSampleRate = rate;
            }
        }
    }

    handleMessage(e) {
        const data = e.data;
        if (!data) return;
        if (data instanceof ArrayBuffer) {
            if (this.useWasm && this.fatKernel) {
                const u8 = new Uint8Array(data);
                this._updateStreamRate(u8);
                this.fatKernel.push_packet(u8);
            }
            return;
        }

        if (data.type === 'init-dsp-kernel' || data.command === 'init-dsp-kernel') {
            if (data.wasmBytes || data.command === 'init-dsp-kernel') {
                try {
                    const wasmModule = initSync(data.wasmBytes);
                    this.dspMemory = wasmModule.memory;
                    this.fatKernel = new FatKernel(this.BUFFER_SIZE);
                    this.useWasm = true;
                    this.refreshViews(true);
                    // The kernel needs the render rate for two things and neither is
                    // resampling (see M8): the concealment fade schedule, and the
                    // prebuffer gate's frame count. Without this it assumes 48 kHz, which
                    // is wrong by 9% on 44.1 kHz-only hardware.
                    this.fatKernel.set_sample_rate(this.sampleRateVal);
                    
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
                // 128 frames, not the 48 that used to stand here. A render quantum is
                // 128 frames, so the buffer is refilled in 128-frame steps and a
                // 48-frame target is below the granularity of the thing it is
                // targeting — it guaranteed a permanent underrun, and the UI still
                // called it "1 ms". 128 * scale is 2.67 ms at 48 kHz and is the
                // genuine floor for this architecture.
                'audiophile': 128,   // 2.67ms — one render quantum, wired LAN only
                'studio': 240,       // 5ms
                'low_latency': 960,  // 20ms
                'standard': 2400,    // 50ms
                'robust': 7200,      // 150ms
                'auto': 1440         // default 30ms — balanced latency vs. stability
            };
            this.TARGET_HEADROOM = (rates[this.profile] || 2400) * this.scale;
            // `targetMs` wins when the sender supplies one. The receiver UI sends
            // profile names this table has never contained ('instant', 'esports',
            // 'max', 'bluetooth'), and every one of them silently landed on the
            // `|| 2400` fallback — so the "esports" preset was 50 ms of buffer. The
            // same message already carries the number the user actually chose, so use
            // it, floored at one 128-frame render quantum because the buffer cannot be
            // refilled in finer steps than that.
            const askedMs = Number(data.targetMs);
            if (Number.isFinite(askedMs) && askedMs > 0) {
                const RENDER_QUANTUM = 128;
                const asked = Math.round((askedMs / 1000) * sampleRate);
                this.TARGET_HEADROOM = Math.max(RENDER_QUANTUM, asked);
            }
            this.baseHeadroom = this.TARGET_HEADROOM;
            // The floor the adaptive path decays back to on a healthy network. It used
            // to be recomputed from the profile name at every decay step, which
            // disagreed with `baseHeadroom` for any profile outside the table.
            this.profileHeadroom = this.TARGET_HEADROOM;
            if (this.useWasm && this.fatKernel && data.key) {
                this.fatKernel.set_crypto_key(data.key);
            }
        } else if (data.type === 'reset' || data.command === 'reset') {
            // The kernel exposes no `reset`; the closest thing it has is a read
            // pointer, and forcing that would desynchronise the writer. What a
            // reset has to do from here is forget the *tracking* state, so a
            // restarted stream is not measured against the old one's occupancy.
            this.smoothedCount = this.TARGET_HEADROOM;
            this.jitterStats = null;
            this.framesSinceJitterUpdate = 0;
            this.pathCoordinator.resetSequence();
        } else if (data.type === 'reset-sequence' || data.command === 'reset-sequence') {
            this.pathCoordinator.resetSequence();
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
                this._updateStreamRate(u8);
                this.fatKernel.push_packet(u8);
            }
        } else if (data.type === 'set-room-sync-offset' || data.command === 'set-room-sync-offset') {
            this.roomSyncOffsetMs = Number(data.offsetMs) || 0;
        } else if (data.type === 'set-clock-offset' || data.command === 'set-clock-offset') {
            this.clockOffsetMs = Number(data.offsetMs) || 0;
            // The RTT half of this message *does* have a consumer: it is the
            // input `PathCoordinator.recordRtt` was written for and never
            // received, so the QoS tier logic ran with `lastRttMs` permanently 0
            // and could never see a congested link.
            const rtt = Number(data.rttMs);
            if (Number.isFinite(rtt) && rtt > 0) {
                this.pathCoordinator.recordRtt(rtt);
            }
        } else if (data.type === 'set-gain' || data.command === 'set-gain') {
            const g = Number(data.gain);
            // 0..4 linear. The UI slider is 0-200 %, so 2.0 is its top; the
            // headroom above that is for a future trim, not for the slider.
            this.outputGain = Number.isFinite(g) ? Math.max(0, Math.min(4, g)) : 1.0;
        }
    }

    drainIPC() {
        if (!this.sharedBuffer || !this.sharedPointers || !this.sharedPayload || !this.useWasm || !this.fatKernel) return;
        const writeHead = Atomics.load(this.sharedPointers, this.idxWriteHead);
        let readTail = Atomics.load(this.sharedPointers, this.idxReadTail);
        const ringCapacity = this.sharedPayload.length;
        const prefix = this._prefixScratch;
        const prefixView = this._prefixView;

        // RT-08: how many packets this quantum may decode. Past half the ring the
        // producer is about to overwrite packets this side has not decoded yet and
        // the allowance comes off entirely — see `DrainBudget`.
        const allowance = this._drain.begin(((writeHead - readTail) >>> 0), ringCapacity);
        let drained = 0;

        while (((writeHead - readTail) >>> 0) >= 4) {
            // Checked before the work, not after: the point is to not start a
            // decode this quantum cannot afford to finish.
            if (drained >= allowance) break;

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

            // Update stream sample rate from 32-byte RTP header if present
            this._updateStreamRate(dest);

            // Push directly to Wasm Fat Kernel!
            this.fatKernel.push_packet(dest);
            drained++;
        }

        // RT-08: spend what was used and track the arrival rate the allowance is
        // derived from.
        this._drain.end(drained, ((writeHead - readTail) >>> 0));
    }

    process(_inputs, outputs, _parameters) {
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

            // B3/M9: symmetric adaptation.
            //
            // The rise is unchanged — 10 ms per loss event, capped at 150 ms — because
            // reacting fast to loss is correct. The *fall* was the defect: a flat
            // 1 sample per callback, which is 375 samples ≈ 7.8 ms per second of clean
            // audio against 10 ms added by a single loss event. One lost packet per
            // second therefore ratcheted upward forever, and with `maxTarget` a multiple
            // of this value the ceiling climbed with it — a session that had seen a few
            // dozen loss events was running a 600 ms buffer and had no path back.
            //
            // The fall is now proportional to the excess with a ~2 s time constant, so a
            // 100 ms excess gives back ~50 ms in the first second — five times faster
            // than a loss event adds — while a small excess still decays at the same
            // *relative* rate. The additive floor is what guarantees it actually reaches
            // the default rather than approaching it asymptotically.
            const defaultHeadroom = this.profileHeadroom || (1440 * this.scale);
            if (lossEvents > 0) {
                this.baseHeadroom = Math.min(this.baseHeadroom + (480 * this.scale * lossEvents), 7200 * this.scale);
            } else {
                const excess = this.baseHeadroom - defaultHeadroom;
                if (excess > 0) {
                    const callbackSeconds = 128 / this.sampleRateVal;
                    const relative = excess * (callbackSeconds / 2.0);
                    this.baseHeadroom = Math.max(
                        defaultHeadroom,
                        this.baseHeadroom - Math.max(relative, 1.0 * this.scale)
                    );
                }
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
                // C3/U2: the QoS score's jitter input. `PathCoordinator` used to derive
                // its own from per-packet arrival deltas it was never given, so its
                // jitter EWMA was permanently 0. This spread is measured on the same
                // occupancy history the target below is derived from, so the score and
                // the buffer agree about what the link is doing.
                this.pathCoordinator.recordJitter((jitterVariance * 1000) / this.sampleRateVal);
                
                // Adaptive target headroom (NetEQ)
                // Base target + 1.25x the measured jitter variance, bounded by profile limits.
                //
                // B3/M9: the bound was `baseHeadroom * 4`, which at the 150 ms cap on
                // `baseHeadroom` is a 600 ms ceiling — six times any arrival tail this
                // transport has been measured to have, and indistinguishable from a stall
                // to a listener. 2× plus the same absolute 150 ms cap the rise obeys, so
                // the two halves of the policy agree on one number.
                const maxTarget = Math.min(this.baseHeadroom * 2, 7200 * this.scale);
                let dynamicTarget = this.baseHeadroom + (jitterVariance * 1.25);
                dynamicTarget = Math.max(this.baseHeadroom, Math.min(dynamicTarget, maxTarget));
                
                // Smoothly adapt the TARGET_HEADROOM to prevent ASRC shock.
                //
                // `audiophile` used to be excluded from this and pinned to its base
                // target with "no drift adaptation". A profile at the buffer floor is
                // the one that most needs to grow under jitter, not the one that can
                // afford to ignore it; excluding it meant the lowest-latency profile
                // was also the only one with no recovery path.
                this.TARGET_HEADROOM = (this.TARGET_HEADROOM * 0.95) + (dynamicTarget * 0.05);
            }
            
            // EWMA: alpha=0.012 — slow enough to ignore UDP burst spikes (~83 callbacks
            // to settle), fast enough to track genuine drift. For the three low-latency
            // profiles we use a faster alpha (0.05) to track jitter aggressively.
            // `audiophile` used to sit at alpha=1.0, which is not smoothing at all —
            // the "smoothed" count was the raw instantaneous occupancy, so every
            // packet-arrival ripple went straight into the PLL ratio.
            let alpha = (this.profile === 'audiophile' || this.profile === 'studio' || this.profile === 'low_latency') ? 0.05 : 0.012;
            this.smoothedCount = (1.0 - alpha) * this.smoothedCount + alpha * buffered;

            const baseRatio = this.streamSampleRate > 0 && this.sampleRateVal > 0
                ? (this.streamSampleRate / this.sampleRateVal)
                : 1.0;
            const syncTrimFrames = (this.roomSyncOffsetMs * this.streamSampleRate) / 1000.0;
            const effectiveTarget = Math.max(128, this.TARGET_HEADROOM + syncTrimFrames);
            const isStudio = this.profile === 'studio' || this.profile === 'audiophile';

            // Execute DSP + ASRC + Playback Pull
            const t0 = this.hasPerfClock ? performance.now() : 0;
            const appliedRatio = this.fatKernel.read_audio_block(frameCount, this.smoothedCount, effectiveTarget, baseRatio, isStudio);
            if (this.hasPerfClock) {
                // EWMA over callbacks, so one scheduling hiccup does not read as load.
                this.execMsEwma = this.execMsEwma * 0.95 + (performance.now() - t0) * 0.05;
            }
            if (Number.isFinite(appliedRatio) && appliedRatio > 0 && baseRatio > 0) {
                this.appliedPpm = ((appliedRatio / baseRatio) - 1.0) * 1e6;
            }
            
            // Direct register index copy eliminates 3,000 Float32Array view allocations per second
            const gain = this.outputGain;
            if (gain === 1.0) {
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
            } else if (hasStereoOutput) {
                for (let i = 0; i < frameCount; i++) {
                    outL[i] = this.outViewL[i] * gain;
                    outR[i] = this.outViewR[i] * gain;
                }
            } else {
                for (let i = 0; i < frameCount; i++) {
                    outL[i] = this.outViewL[i] * gain;
                }
            }
            
            this.framesSinceReport += frameCount;
            if (this.framesSinceReport >= this.sampleRateVal * 0.5) {
                this.framesSinceReport = 0;
                // C3/U2: every field name in this payload used to be one the page does
                // not read. `main-receiver.ts` reads `bufferMs`, `targetMs`, `driftPpm`,
                // `underruns`, `droppedPackets`, `receivedPackets`,
                // `outOfOrderPackets`, `truePeakDb` and `profile`; this posted
                // `bufferCount`, `smoothedCount`, `underrunCount`, `dropped`,
                // `received`, `ooo`, `tpL`/`tpR` and nothing at all for the rest. Not
                // one name matched, and nothing else in the tree read the old names
                // either. Two consequences the page showed a user: the buffer readout
                // rendered the literal string "undefined ms", and — because
                // `totalDrops` and `actualTrims` were therefore always 0 — the health
                // verdict read "100% Bit-Perfect (Active Sync)" unconditionally, over
                // any stream, however broken. That is a hardcoded claim of the same
                // class as U1's preset milliseconds, on the one field a user would
                // check to find out whether the stream is healthy.
                //
                // Fields with no source are *omitted* rather than filled with a
                // plausible zero: the page guards each on `typeof !== 'undefined'`, so
                // an absent `lufsIntegrated` leaves that chip untouched instead of
                // asserting -24 LUFS. There is no loudness meter on the WASM path
                // (`LoudnessKernel` is not wired into `FatKernel`), so that is the
                // honest state of it.
                const frameMs = 1000 / this.sampleRateVal;
                // The QoS epoch is the interval between reports (0.5 s), scored from the
                // kernel's own post-decrypt, post-reorder counters rather than from a
                // sequence-gap estimate. `pqs` is omitted until an epoch has actually
                // been scored, because the page defaults an absent value and must not be
                // handed an initial 1.0 to display as a measurement.
                const rxTotal = this.fatKernel.received_packets;
                const dropTotal = this.fatKernel.dropped_packets;
                const qos = this.pathCoordinator.recordEpoch(
                    Math.max(0, rxTotal - this.lastReportReceived),
                    Math.max(0, dropTotal - this.lastReportDropped),
                );
                this.lastReportReceived = rxTotal;
                this.lastReportDropped = dropTotal;
                this.port.postMessage({
                    type: 'telemetry',
                    bufferMs: +(buffered * frameMs).toFixed(1),
                    targetMs: +(this.TARGET_HEADROOM * frameMs).toFixed(1),
                    smoothedMs: +(this.smoothedCount * frameMs).toFixed(1),
                    driftPpm: Math.round(this.appliedPpm),
                    profile: this.profile,
                    sampleRate: this.sampleRateVal,
                    underruns: this.fatKernel.get_underruns(),
                    droppedPackets: this.fatKernel.dropped_packets,
                    // C6/M7: was `recoveredPackets: this.fatKernel.recovered_packets`, a
                    // counter nothing ever incremented — the page was being told "0
                    // recovered" for the life of every session and it happened to be
                    // true. What actually happens to a lost packet is concealment, so
                    // that is what is reported: frames the AR predictor generated
                    // because the ring had nothing to give.
                    concealedFrames: this.fatKernel.get_concealed_frames(),
                    replayedPackets: this.fatKernel.replayed_packets,
                    outOfOrderPackets: this.fatKernel.out_of_order_packets,
                    receivedPackets: this.fatKernel.received_packets,
                    // The max of the two channels, for the single-number headroom chip.
                    // `tpL`/`tpR` are now genuinely per-channel: the worklet used to
                    // send `get_true_peak_db()` as both, so the right meter was the
                    // left channel's value on any asymmetric material (C1 `tpR`).
                    truePeakDb: +this.fatKernel.get_true_peak_db().toFixed(1),
                    tpL: +this.fatKernel.get_true_peak_l_db().toFixed(1),
                    tpR: +this.fatKernel.get_true_peak_r_db().toFixed(1),
                    // RT-08: the drain budget, so a render thread that is being
                    // asked for more than it can do in a quantum is visible from
                    // the page instead of only audible as a click. A backlog that
                    // does not fall back to zero, or a rising flush count, is the
                    // decode outgrowing the render thread.
                    drainRate: +this._drain.rateEwma.toFixed(2),
                    drainBacklogBytes: this._drain.backlogBytes,
                    drainFlushes: this._drain.flushes,
                    outputGain: this.outputGain,
                    clockOffsetMs: this.clockOffsetMs,
                    roomSyncOffsetMs: this.roomSyncOffsetMs,
                    ...(this.hasPerfClock ? {
                        executionMs: +this.execMsEwma.toFixed(2),
                        // Against the quantum's own wall-clock budget, not against a
                        // fixed 2.67 ms: `frameCount` is 128 today but the spec does
                        // not promise it.
                        loadPercentage: Math.round((this.execMsEwma / (frameCount * frameMs)) * 100),
                    } : {}),
                    ...(qos ? {
                        pqs: qos.pqs,
                        linkLossPercent: qos.lossRatePercent,
                        linkJitterMs: qos.jitterMs,
                        linkRttMs: qos.rttMs,
                    } : {}),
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
