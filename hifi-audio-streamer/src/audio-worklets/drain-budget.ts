/**
 * RT-08: the per-quantum decode allowance for the playback worklet's packet ring.
 *
 * `pcm-player`'s `drainIPC()` runs inside `process()`, which has 2.67 ms of wall
 * clock for 128 frames at 48 kHz. Every packet it takes off the ring costs an
 * AEAD open, a header parse, an anti-replay check, a jitter-buffer insert and a
 * PCM or Opus decode. The loop used to run until the ring was empty, so the work
 * one render quantum had to do was whatever the producer happened to have queued.
 *
 * The producer is the *main thread* (`_playerRingBuffer.push()` in
 * `main-receiver.ts`), which makes that quantity a function of main-thread
 * scheduling rather than of the network: one long task elsewhere on the page — a
 * layout, a GC, a framework render — and every packet that arrived behind it is
 * pushed in a single macrotask. The next quantum inherits all of them, overruns
 * its deadline, and the output underruns. The arrival of *more* audio is what
 * produces the click.
 *
 * This bounds that. Leftovers wait for the next quantum, 2.67 ms later, which is
 * well inside the jitter buffer's target headroom (30 ms by default, 1 ms in the
 * `audiophile` profile — see `TARGET_HEADROOM`).
 *
 * It cannot throttle the stream. Credit accrues by at least `floor` every quantum
 * — 8 packets per 2.67 ms, about 3,000 a second, against the ~840 a second the
 * sender emits at its highest packet rate (UDP PCM at 48 kHz) and ~200 for Opus.
 * Sustained arrival above the floor is a stream this machine cannot decode at all.
 *
 * The decode still belongs off the render thread. Moving it is a larger change,
 * because the jitter buffer, PLC, DSP and ASRC live in the same Wasm kernel as
 * the decoder and splitting them needs a second, decoded-PCM ring. This bounds
 * the damage until then, and reports it: see `rateEwma`, `backlogBytes` and
 * `flushes` in the worklet's telemetry message.
 */
export class DrainBudget {
    /** Packets always permitted, however little credit has accrued. */
    readonly floor: number;
    /** Accrued allowance, in packets. */
    credit: number = 0;
    /** Arrivals per quantum, smoothed. The ceiling is derived from this. */
    rateEwma: number = 0;
    /** Times a backlog past half the ring forced an unbounded pass. */
    flushes: number = 0;
    /** Bytes left on the ring after the last pass. Zero in a healthy stream. */
    backlogBytes: number = 0;

    private flushing: boolean = false;

    constructor(floor: number = 8) {
        this.floor = floor;
    }

    /**
     * The number of packets this quantum may decode.
     *
     * Returns `Infinity` once the backlog passes half the ring: at that point the
     * producer is about to overwrite packets this side has not decoded yet, and a
     * lost packet costs more than a late quantum. Reaching it means the stream was
     * already interrupted, and the work is bounded by the ring's capacity anyway.
     */
    begin(backlogBytes: number, ringCapacity: number): number {
        this.backlogBytes = backlogBytes;

        if (backlogBytes * 2 >= ringCapacity) {
            this.flushing = true;
            this.flushes++;
            return Infinity;
        }
        this.flushing = false;

        // Relative to the measured rate, not a fixed number, because the
        // per-packet cost is not fixed either: an Opus frame is roughly twenty
        // times the work of a small PCM packet, and there are a quarter as many of
        // them, so one constant cannot bound both. Eight quanta of arrivals is the
        // largest burst worth catching up on in a single pass.
        const ceiling = Math.max(this.floor * 2, this.rateEwma * 8);
        this.credit = Math.min(this.credit + this.floor + this.rateEwma, ceiling);
        return Math.max(this.floor, this.credit);
    }

    /**
     * Record what the quantum actually did. `backlogBytes` is what remains on the
     * ring afterwards.
     *
     * A flush is a recovery pass, not a measurement, so it neither earns credit
     * nor keeps it — and it does not feed `rateEwma` either. Draining a thousand
     * packets in one pass is not evidence that a thousand a quantum are arriving,
     * and letting it count as such would raise `ceiling` by an order of magnitude
     * for the next ~100 quanta: the bound would come off exactly when the render
     * thread has just demonstrated it cannot keep up.
     */
    end(drained: number, backlogBytes: number): void {
        if (this.flushing) {
            this.credit = 0;
        } else {
            this.credit = Math.max(0, this.credit - drained);
            this.rateEwma = this.rateEwma * 0.99 + drained * 0.01;
        }
        this.backlogBytes = backlogBytes;
    }
}
