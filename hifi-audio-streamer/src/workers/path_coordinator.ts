// @ts-nocheck
/**
 * path_coordinator.js — Network QoS Coordinator & Dynamic Bitrate/Codec Shaping Engine
 *
 * Monitors real-time transport telemetry (packet loss rate, inter-arrival jitter, RTT,
 * and multi-path deduplication rates) across WebTransport QUIC, WebRTC DataChannels, and TCP pipes.
 * Dynamically signals `qos-adaptation` events to adjust FEC density (0%, 1:2, 1:1),
 * codec selection (32-bit Float -> 24-bit PCM -> Hybrid Opus/PCM), and Kalman DLL target buffer
 * depth automatically without dropping audio frames or tearing down connections.
 */

export class PathCoordinator {
    constructor(options = {}) {
        this.onQosAdaptation = options.onQosAdaptation || (() => {});
        this.sampleRate = options.sampleRate || 48000;
        this.currentTier = 1; // 1: Audiophile Ultra-Lossless, 2: Studio Protected, 3: Hybrid Safe
        this.fecDensity = '0%'; // '0%', '1:2', '1:1'
        this.lastLossRate = 0.0;
        this.lastJitterMs = 0.0;
        this.lastRttMs = 0.0;
        this.lastSeqSeen = 0;
        this.packetsReceived = 0;
        this.packetsDropped = 0;
        this.evaluationIntervalMs = options.intervalMs || 1000;
        this.pqs = 1.0;
        this._intervalId = null;
    }

    start() {
        if (this._intervalId) return;
        this._intervalId = setInterval(() => this.evaluateMetrics(), this.evaluationIntervalMs);
    }

    stop() {
        if (this._intervalId) {
            clearInterval(this._intervalId);
            this._intervalId = null;
        }
    }

    /**
     * Feed per-packet sequence telemetry from transport listener (`receiver.html`).
     * @param {number} seq - Sequence number of arriving datagram packet.
     * @param {number} arrivalDeltaMs - Inter-arrival delta in milliseconds.
     */
    recordPacketArrival(seq, arrivalDeltaMs = 2.67) {
        this.packetsReceived++;
        if (this.lastSeqSeen !== 0 && seq > this.lastSeqSeen + 1) {
            const gap = (seq - this.lastSeqSeen - 1) >>> 0;
            if (gap < 100) {
                this.packetsDropped += gap;
            }
        }
        this.lastSeqSeen = seq;

        // Exponential Moving Average (EMA) for Inter-Arrival Jitter calculation
        const expectedDelta = (128 / this.sampleRate) * 1000.0; // ~2.67ms for 128 samples @ 48kHz
        const instantaneousJitter = Math.abs(arrivalDeltaMs - expectedDelta);
        this.lastJitterMs = 0.9 * this.lastJitterMs + 0.1 * instantaneousJitter;
    }

    /**
     * Feed RTT telemetry from STUN/ICE heartbeat or WebTransport QUIC statistics.
     * @param {number} rttMs - Round-trip time in milliseconds.
     */
    recordRtt(rttMs) {
        this.lastRttMs = 0.8 * this.lastRttMs + 0.2 * rttMs;
    }

    /**
     * Periodic evaluation loop deciding whether to upgrade or downgrade QoS tier.
     */
    evaluateMetrics() {
        const total = this.packetsReceived + this.packetsDropped;
        if (total === 0) return;

        // FIX(M2): Guard against epochs where only gap-detected drops arrive with zero
        // confirmed received packets (e.g. before the stream starts). Without this guard
        // the loss rate is reported as 100% which immediately triggers an emergency tier
        // change before any real data has been seen.
        if (this.packetsReceived === 0) {
            this.packetsReceived = 0;
            this.packetsDropped = 0;
            return;
        }

        const lossRatePercent = (this.packetsDropped / total) * 100.0;
        this.lastLossRate = lossRatePercent;

        // Reset epoch counters
        this.packetsReceived = 0;
        this.packetsDropped = 0;

        // PQS Update
        if (lossRatePercent === 0 && this.lastJitterMs <= 2.0 && this.lastRttMs <= 50.0) {
            this.pqs = Math.min(1.0, this.pqs + 0.02);
        } else {
            const penalty = (lossRatePercent * 0.2) + (this.lastJitterMs * 0.01) + (this.lastRttMs > 100 ? 0.05 : 0);
            this.pqs = Math.max(0.0, this.pqs - penalty);
        }

        // Emergency drop (bypass hysteresis for severe impairment)
        if (lossRatePercent > 5.0 || this.lastJitterMs > 20.0) {
            this.pqs = Math.min(this.pqs, 0.2);
        }

        let newTier = this.currentTier;
        let reason = '';

        if (this.currentTier === 1) {
            if (this.pqs < 0.4) { newTier = 3; reason = 'PQS collapsed (<0.4)'; }
            else if (this.pqs < 0.7) { newTier = 2; reason = 'PQS degraded (<0.7)'; }
        } else if (this.currentTier === 2) {
            if (this.pqs < 0.4) { newTier = 3; reason = 'PQS degraded (<0.4)'; }
            else if (this.pqs > 0.95) { newTier = 1; reason = 'PQS stabilized (>0.95)'; }
        } else if (this.currentTier === 3) {
            if (this.pqs > 0.95) { newTier = 1; reason = 'PQS fully recovered (>0.95)'; }
            else if (this.pqs > 0.7) { newTier = 2; reason = 'PQS improved (>0.7)'; }
        }

        let newFec = this.fecDensity;
        let newFormatTag = 1;
        
        if (newTier === 1) { newFec = '0%'; newFormatTag = 1; }
        else if (newTier === 2) { newFec = '1:2'; newFormatTag = 4; }
        else if (newTier === 3) { newFec = '1:1'; newFormatTag = 5; }

        if (newTier !== this.currentTier || newFec !== this.fecDensity) {
            const oldTier = this.currentTier;
            this.currentTier = newTier;
            this.fecDensity = newFec;

            const adaptationPayload = {
                type: 'qos-adaptation',
                oldTier,
                newTier,
                formatTag: newFormatTag,
                fecDensity: newFec,
                lossRatePercent: Number(lossRatePercent.toFixed(2)),
                jitterMs: Number(this.lastJitterMs.toFixed(2)),
                rttMs: Number(this.lastRttMs.toFixed(2)),
                reason
            };

            this.onQosAdaptation(adaptationPayload);
            // FIX(L3): window is undefined in AudioWorklet context — this dispatchEvent
            // is intentional dead-code in the worklet, used only when PathCoordinator
            // is constructed on the main thread (e.g., for testing or future use).
            if (typeof window !== 'undefined') {
                window.dispatchEvent(new CustomEvent('qos-adaptation', { detail: adaptationPayload }));
            }
        }
    }

    getSummary() {
        return {
            tier: this.currentTier,
            fecDensity: this.fecDensity,
            lossRatePercent: Number(this.lastLossRate.toFixed(2)),
            jitterMs: Number(this.lastJitterMs.toFixed(2)),
            rttMs: Number(this.lastRttMs.toFixed(2)),
            pqs: Number(this.pqs.toFixed(2))
        };
    }
}

