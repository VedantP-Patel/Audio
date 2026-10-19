import assert from 'assert';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';
import { DrainBudget } from '../src/audio-worklets/drain-budget.ts';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

console.log('\n── RT-08: bounded AudioWorklet packet drain ──\n');

// The real geometry. `main-receiver.ts` allocates `new SharedArrayBuffer(256 +
// 512 * 1024)`, the render quantum is 128 frames, and UDP PCM at 48 kHz is the
// sender's highest packet rate.
const RING = 512 * 1024;
const QUANTUM_MS = (128 / 48000) * 1000; // 2.667
const PACKET_BYTES = 500; // payload + the ring's 4-byte length prefix
const WORST_CASE_PPS = 840;
const ARRIVALS_PER_QUANTUM = (WORST_CASE_PPS * QUANTUM_MS) / 1000; // ~2.24

// 1. The floor is a floor. This is what makes the bound safe rather than a rate
//    limiter: whatever the state of the credit, a quantum may always do 8
//    packets, which is ~3,000 a second against the producer's 840.
{
    const b = new DrainBudget(8);
    assert.ok(b.begin(0, RING) >= 8, 'cold start must already permit the floor');
    b.end(0, 0);

    let min = Infinity;
    for (let q = 0; q < 5000; q++) {
        // A permanently non-empty ring, spending the whole allowance every pass —
        // the most credit-starved state reachable without a flush.
        const allowance = b.begin(4000, RING);
        min = Math.min(min, allowance);
        b.end(Math.floor(allowance), 4000);
    }
    assert.ok(min >= 8, `allowance fell to ${min}, below the floor`);
    console.log(`✔ [1/6] Floor holds under 5,000 credit-starved quanta (min allowance ${min.toFixed(2)}).`);
}

// 2. It cannot throttle the stream. 53 seconds of the sender's worst-case packet
//    rate, arriving evenly: nothing may accumulate and no flush may be needed.
{
    const b = new DrainBudget(8);
    let arrived = 0;
    let drainedTotal = 0;
    let maxQueued = 0;

    for (let q = 0; q < 20000; q++) {
        arrived += ARRIVALS_PER_QUANTUM;
        const queued = arrived - drainedTotal;
        maxQueued = Math.max(maxQueued, queued);
        const allowance = b.begin(queued * PACKET_BYTES, RING);
        const drained = Math.min(Math.floor(queued), allowance);
        drainedTotal += drained;
        b.end(drained, (arrived - drainedTotal) * PACKET_BYTES);
    }

    assert.strictEqual(b.flushes, 0, 'a healthy stream must never reach a flush pass');
    assert.ok(maxQueued < 8, `backlog reached ${maxQueued.toFixed(2)} packets on a healthy stream`);
    assert.ok(
        drainedTotal >= Math.floor(arrived) - 1,
        `${(arrived - drainedTotal).toFixed(2)} packets left undrained after 53 s`
    );
    // The rate the ceiling is derived from has to actually track the producer.
    assert.ok(
        Math.abs(b.rateEwma - ARRIVALS_PER_QUANTUM) < 0.25,
        `rateEwma ${b.rateEwma.toFixed(3)} does not track ${ARRIVALS_PER_QUANTUM.toFixed(3)}`
    );
    console.log(
        `✔ [2/6] 840 pkt/s for 53 s: 0 flushes, peak backlog ${maxQueued.toFixed(2)} pkt, ` +
        `rateEwma ${b.rateEwma.toFixed(3)} vs. ${ARRIVALS_PER_QUANTUM.toFixed(3)} arriving.`
    );
}

// 3. The scenario RT-08 exists for: a 100 ms main-thread stall pushes everything
//    that arrived behind it in one macrotask. The next quantum must not inherit
//    the whole burst, and the residue must clear well inside the jitter buffer.
{
    const b = new DrainBudget(8);
    for (let q = 0; q < 5000; q++) {
        b.begin(2000, RING);
        b.end(ARRIVALS_PER_QUANTUM, 2000);
    }

    const BURST = Math.round(WORST_CASE_PPS * 0.1); // 84 packets
    assert.ok(BURST * PACKET_BYTES * 2 < RING, 'a 100 ms stall is not half the ring');

    const first = b.begin(BURST * PACKET_BYTES, RING);
    assert.ok(Number.isFinite(first), 'a 100 ms stall must not trigger the flush path');
    assert.ok(first < BURST / 2, `one quantum was allowed ${first.toFixed(1)} of ${BURST} packets`);

    let pending = BURST - Math.min(BURST, first);
    b.end(Math.min(BURST, first), pending * PACKET_BYTES);
    let quanta = 1;
    while (pending > 0.5 && quanta < 10000) {
        pending += ARRIVALS_PER_QUANTUM; // the stream does not pause to let us catch up
        const allowance = b.begin(pending * PACKET_BYTES, RING);
        const drained = Math.min(pending, allowance);
        pending -= drained;
        b.end(drained, pending * PACKET_BYTES);
        quanta++;
    }

    const recoveryMs = quanta * QUANTUM_MS;
    assert.ok(pending <= 0.5, `burst never cleared: ${pending.toFixed(2)} packets left`);
    // 30 ms is `TARGET_HEADROOM` in the default `auto` profile, so a backlog that
    // clears inside it is inaudible; the `audiophile` profile's 1 ms target is a
    // deliberate trade the user opts into.
    assert.ok(recoveryMs < 30, `burst took ${recoveryMs.toFixed(1)} ms to clear`);
    assert.strictEqual(b.flushes, 0, 'no flush should have been needed');
    console.log(
        `✔ [3/6] 100 ms stall (${BURST} pkt): first quantum capped at ${first.toFixed(1)}, ` +
        `cleared in ${quanta} quanta / ${recoveryMs.toFixed(1)} ms (target headroom 30 ms).`
    );
}

// 4. The escape hatch. Past half the ring the producer is about to overwrite
//    packets this side has not read, and a lost packet costs more than a late
//    quantum, so the bound comes off entirely.
{
    const b = new DrainBudget(8);
    const belowHalf = b.begin(RING / 2 - PACKET_BYTES, RING);
    assert.ok(Number.isFinite(belowHalf), 'just under half the ring must stay bounded');
    assert.strictEqual(b.flushes, 0);
    b.end(0, RING / 2 - PACKET_BYTES);

    assert.strictEqual(b.begin(RING / 2, RING), Infinity, 'half the ring must flush');
    assert.strictEqual(b.flushes, 1, 'the flush must be counted for telemetry');
    b.end(600, 0);
    assert.strictEqual(b.begin(RING, RING), Infinity, 'a full ring must flush');
    assert.strictEqual(b.flushes, 2);
    console.log('✔ [4/6] Unbounded flush arms at exactly half the ring and is counted.');
}

// 5. A flush is recovery, not measurement. If the 600 packets it drained fed the
//    EWMA, `ceiling` would rise by an order of magnitude for the next ~100 quanta
//    — the bound would come off just after the render thread proved it cannot keep
//    up.
{
    const b = new DrainBudget(8);
    for (let q = 0; q < 2000; q++) {
        const allowance = b.begin(2000, RING);
        b.end(Math.min(allowance, ARRIVALS_PER_QUANTUM), 2000);
    }
    const rateBefore = b.rateEwma;
    const steady = b.begin(2000, RING);
    b.end(ARRIVALS_PER_QUANTUM, 2000);

    b.begin(RING / 2, RING);
    b.end(600, 0);
    assert.strictEqual(b.credit, 0, 'no credit may survive a flush');
    assert.strictEqual(
        b.rateEwma.toFixed(9),
        rateBefore.toFixed(9),
        `flush moved rateEwma from ${rateBefore} to ${b.rateEwma}`
    );

    const after = b.begin(2000, RING);
    assert.ok(Number.isFinite(after), 'the quantum after a flush must be bounded again');
    assert.ok(
        after <= steady + 1e-9,
        `post-flush allowance ${after.toFixed(2)} exceeds the steady-state ${steady.toFixed(2)}`
    );
    console.log(
        `✔ [5/6] Flush leaves credit 0, rateEwma untouched (${rateBefore.toFixed(3)}), ` +
        `next allowance ${after.toFixed(2)} <= steady ${steady.toFixed(2)}.`
    );
}

// 6. The policy is only worth testing if the worklet is the thing using it.
{
    const player = fs.readFileSync(
        path.join(__dirname, '../src/audio-worklets/pcm-player.ts'),
        'utf8'
    );
    assert.ok(player.includes("from './drain-budget'"), 'pcm-player must import DrainBudget');
    assert.ok(/this\._drain\s*=\s*new DrainBudget\(/.test(player), 'must construct a DrainBudget');
    assert.ok(/this\._drain\.begin\(/.test(player), 'drainIPC must ask for an allowance');
    assert.ok(/this\._drain\.end\(/.test(player), 'drainIPC must settle the allowance');
    assert.ok(
        /if \(drained >= allowance\) break;/.test(player),
        'the drain loop must break on the allowance'
    );
    // The guard has to sit inside the loop, before the decode — checking after the
    // work would let one packet past the bound every quantum.
    const loopStart = player.indexOf('while (((writeHead - readTail) >>> 0) >= 4)');
    const guard = player.indexOf('if (drained >= allowance) break;');
    const push = player.indexOf('this.fatKernel.push_packet(dest);');
    assert.ok(loopStart > 0 && guard > loopStart && push > guard, 'guard must precede the decode');
    // Matched on the field and its source, not on the exact expression: C3/U2
    // rounds these for the wire (`+this._drain.rateEwma.toFixed(2)`), and a test
    // that pins the formatting is testing the formatting.
    assert.ok(/drainRate:[^,]*_drain\.rateEwma/.test(player), 'telemetry must export the rate');
    assert.ok(/drainBacklogBytes:[^,]*_drain\.backlogBytes/.test(player));
    assert.ok(/drainFlushes:[^,]*_drain\.flushes/.test(player));
    console.log('✔ [6/6] pcm-player.ts is wired to DrainBudget, guard precedes the decode.');
}

console.log('\n=============================================================');
console.log('🚀 ALL RT-08 BOUNDED DRAIN CHECKS PASSED (6/6)');
console.log('=============================================================\n');
