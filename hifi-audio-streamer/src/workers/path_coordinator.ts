/**
 * path_coordinator.ts — link-quality measurement for the browser receive path.
 *
 * C3/U2. What this file used to claim, in its own docblock, was "Dynamic
 * Bitrate/Codec Shaping": it signalled `qos-adaptation` events carrying an FEC
 * density (`'0%'` / `'1:2'` / `'1:1'`) and a `formatTag` selecting between
 * 32-bit float, 24-bit PCM and "Hybrid Opus/PCM". None of that existed. FEC was
 * deleted from this project (`fec.rs` and the sender-side XOR parity are both
 * gone), nothing anywhere acts on a `formatTag` from a receiver, and no caller
 * ever passed an `onQosAdaptation` callback — the worklet constructs this class
 * with no options at all.
 *
 * It could not have run in any case. `start()` scheduled `evaluateMetrics` with
 * `setInterval`, which does not exist in an `AudioWorkletGlobalScope`, and the
 * only instance lives in the worklet. So `pqs` sat at its initial `1.0` for the
 * life of every session — and `main-receiver.ts` read it, defaulted it to `1.0`
 * when absent, and reported it to the server as a link-quality score, which the
 * broadcaster rendered as a per-listener QoS figure. A constant displayed as a
 * measurement, which is the same defect class as U1's preset milliseconds.
 *
 * So the adaptation half is gone and the measurement half is kept and actually
 * driven: the worklet calls `recordEpoch` with the kernel's own packet counters
 * on its 2 Hz telemetry tick. The kernel already counts received, dropped and
 * out-of-order packets after decrypt and reorder, which is a better loss figure
 * than this class's own sequence-gap arithmetic could produce, so that has gone
 * too.
 */

export interface PathCoordinatorOptions {
    sampleRate?: number;
}

/// A 0..1 link-quality score, plus the three measurements it is derived from.
export interface QosSummary {
    pqs: number;
    lossRatePercent: number;
    jitterMs: number;
    rttMs: number;
}

export class PathCoordinator {
    sampleRate: number;
    lastLossRate: number;
    lastJitterMs: number;
    lastRttMs: number;
    /// Link quality, 0..1. Rises slowly on clean epochs, falls in proportion to
    /// the impairment, and is pinned low on severe impairment so the score cannot
    /// average away a link that is failing right now.
    pqs: number;
    /// True once at least one epoch has been evaluated. Until then the score is
    /// an initial value rather than a reading, and callers must not publish it —
    /// this flag is what stopped the old constant from being displayed.
    hasReading: boolean;

    constructor(options: PathCoordinatorOptions = {}) {
        this.sampleRate = options.sampleRate || 48000;
        this.lastLossRate = 0.0;
        this.lastJitterMs = 0.0;
        this.lastRttMs = 0.0;
        this.pqs = 1.0;
        this.hasReading = false;
    }

    /// Forget the link history without resetting the score to a pristine 1.0.
    ///
    /// Called on `reset-sequence`. The loss figure now comes from the kernel's
    /// counters, so there is no sequence high-water mark to clear here; what
    /// remains is the jitter EWMA, which belongs to the old stream.
    resetSequence() {
        this.lastJitterMs = 0.0;
        this.lastLossRate = 0.0;
    }

    /**
     * Feed RTT telemetry from the page's clock-offset message.
     * @param rttMs - Round-trip time in milliseconds.
     */
    recordRtt(rttMs: number) {
        this.lastRttMs = 0.8 * this.lastRttMs + 0.2 * rttMs;
    }

    /**
     * Feed the buffer-depth spread the worklet already computes, as a jitter proxy.
     * @param spreadMs - Peak-to-peak buffer occupancy over the observation window.
     */
    recordJitter(spreadMs: number) {
        if (!Number.isFinite(spreadMs) || spreadMs < 0) return;
        this.lastJitterMs = 0.9 * this.lastJitterMs + 0.1 * spreadMs;
    }

    /**
     * Evaluate one epoch from the decoder's own counters.
     *
     * @param received - packets decoded since the previous call.
     * @param lost - packets missing since the previous call.
     * @returns the updated summary, or `null` if the epoch was empty — an epoch
     *   with no packets at all is a stream that has not started or has stopped,
     *   and scoring it would report 100% loss for a link that is merely idle.
     */
    recordEpoch(received: number, lost: number): QosSummary | null {
        const total = received + lost;
        if (total === 0 || received === 0) return null;

        const lossRatePercent = (lost / total) * 100.0;
        this.lastLossRate = lossRatePercent;

        if (lossRatePercent === 0 && this.lastJitterMs <= 2.0 && this.lastRttMs <= 50.0) {
            this.pqs = Math.min(1.0, this.pqs + 0.02);
        } else {
            const penalty = (lossRatePercent * 0.2) + (this.lastJitterMs * 0.01) + (this.lastRttMs > 100 ? 0.05 : 0);
            this.pqs = Math.max(0.0, this.pqs - penalty);
        }

        // Severe impairment bypasses the EWMA: a link losing more than 5% of its
        // packets right now must not read as good because it was good a minute ago.
        if (lossRatePercent > 5.0 || this.lastJitterMs > 20.0) {
            this.pqs = Math.min(this.pqs, 0.2);
        }

        this.hasReading = true;
        return this.getSummary();
    }

    getSummary(): QosSummary {
        return {
            pqs: Number(this.pqs.toFixed(2)),
            lossRatePercent: Number(this.lastLossRate.toFixed(2)),
            jitterMs: Number(this.lastJitterMs.toFixed(2)),
            rttMs: Number(this.lastRttMs.toFixed(2)),
        };
    }
}

