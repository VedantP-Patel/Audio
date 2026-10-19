/**
 * Regression test for the four worklet control messages that were routed to
 * methods which did not exist.
 *
 * `pcm-player.ts` carried `// @ts-nocheck`, so `this.fatKernel.set_gain(...)`,
 * `this.fatKernel.reset()`, `this.pathCoordinator.resetSequence()`,
 * `.setRoomSyncOffset()` and `.setClockOffset()` all type-checked fine while
 * naming nothing. Every call site was `?.`-guarded, so the failures were silent:
 * the receiver UI's volume slider did nothing on the WASM path, and
 * `PathCoordinator.lastRttMs` stayed 0 forever, so the QoS tier logic could
 * never observe a congested link.
 *
 * These assertions are on observable state after a `port.onmessage` dispatch,
 * not on the presence of a method name — a future refactor that moves the work
 * elsewhere is free to pass, but one that drops it is not.
 */
import { readFileSync } from 'fs';
import { resolve, dirname } from 'path';
import { fileURLToPath } from 'url';
import assert from 'assert';
import { stripTypeScriptTypes } from 'node:module';
import { DrainBudget } from '../src/audio-worklets/drain-budget.ts';

const __dirname = dirname(fileURLToPath(import.meta.url));
const strip = (p) => stripTypeScriptTypes(readFileSync(resolve(__dirname, p), 'utf8'));

// The real PathCoordinator, not a stub: `resetSequence` and `recordRtt` are the
// two methods under test on that side, and a stub would only assert that this
// file and that file agree with each other.
let PathCoordinator;
{
    const exports = {};
    new Function('exports', `
        ${strip('../src/workers/path_coordinator.ts').replace(/export class/g, 'class').replace(/export /g, '')}
        exports.PathCoordinator = PathCoordinator;
    `)(exports);
    PathCoordinator = exports.PathCoordinator;
}

globalThis.sampleRate = 48000;
let registeredClass = null;
globalThis.registerProcessor = (_name, cls) => { registeredClass = cls; };
class AudioWorkletProcessor {
    constructor() {
        this.posted = [];
        this.port = { postMessage: (m) => this.posted.push(m) };
    }
}
globalThis.AudioWorkletProcessor = AudioWorkletProcessor;
globalThis.PathCoordinator = PathCoordinator;
globalThis.DrainBudget = DrainBudget;

new Function(
    'AudioWorkletProcessor', 'registerProcessor', 'sampleRate',
    strip('../src/audio-worklets/pcm-player.ts').replace(/import .*/g, ''),
)(AudioWorkletProcessor, globalThis.registerProcessor, globalThis.sampleRate);

const HighFidelityPCMPlayer = registeredClass;
const send = (p, data) => p.port.onmessage({ data });

console.log('--- Worklet Control Message Test ---');

// 1. set-gain: the receiver's volume slider. Its only consumer is the worklet —
//    the `createGain` nodes in the page's graph are for crossfeed and RMS trim.
{
    const p = new HighFidelityPCMPlayer();
    assert.strictEqual(p.outputGain, 1.0, 'gain should default to unity');
    send(p, { type: 'set-gain', gain: 0.5 });
    assert.strictEqual(p.outputGain, 0.5, 'set-gain must reach outputGain');
    send(p, { command: 'set-gain', gain: 1.75 });
    assert.strictEqual(p.outputGain, 1.75, 'the `command` alias must work too');

    // Clamped to 0..4, and a non-numeric payload must not poison the hot path
    // with NaN — silence forever is worse than ignoring the message.
    send(p, { type: 'set-gain', gain: 99 });
    assert.strictEqual(p.outputGain, 4, 'gain must clamp at 4');
    send(p, { type: 'set-gain', gain: -3 });
    assert.strictEqual(p.outputGain, 0, 'gain must clamp at 0');
    send(p, { type: 'set-gain', gain: 'loud' });
    assert.strictEqual(p.outputGain, 1.0, 'a non-numeric gain must fall back to unity');
    console.log('  set-gain reaches outputGain, clamps to 0..4, rejects NaN');
}

// 2. set-clock-offset: carries the RTT that PathCoordinator.recordRtt was
//    written for and never received.
{
    const p = new HighFidelityPCMPlayer();
    assert.strictEqual(p.clockOffsetMs, 0);
    assert.strictEqual(p.pathCoordinator.lastRttMs, 0);
    send(p, { type: 'set-clock-offset', offsetMs: -12.5, rttMs: 40 });
    assert.strictEqual(p.clockOffsetMs, -12.5, 'clock offset must be recorded');
    assert(p.pathCoordinator.lastRttMs > 0, 'rttMs must reach PathCoordinator.recordRtt');

    // A missing or zero RTT must not drag the EMA down: absent telemetry is not
    // evidence of a 0 ms link.
    const beforeRtt = p.pathCoordinator.lastRttMs;
    send(p, { type: 'set-clock-offset', offsetMs: 1 });
    assert.strictEqual(p.pathCoordinator.lastRttMs, beforeRtt, 'an absent rttMs must be ignored');
    console.log('  set-clock-offset records the offset and feeds recordRtt');
}

// 3. set-room-sync-offset. No consumer beyond telemetry yet — the worklet has no
//    playout-deadline scheduler — so the assertion is that it is retained and
//    reported rather than dropped on the floor.
{
    const p = new HighFidelityPCMPlayer();
    send(p, { type: 'set-room-sync-offset', offsetMs: 7.25 });
    assert.strictEqual(p.roomSyncOffsetMs, 7.25, 'room sync offset must be recorded');
    console.log('  set-room-sync-offset is retained');
}

// 4. reset / reset-sequence. A reset cannot move the WASM ring's read pointer
//    without desynchronising the writer, so what it must do from here is forget
//    the tracking state — otherwise a restarted stream is measured against the
//    previous stream's occupancy, and its first packet reads as a loss gap.
{
    const p = new HighFidelityPCMPlayer();
    p.pathCoordinator.recordJitter(9.0);
    p.pathCoordinator.recordEpoch(300, 75);
    p.smoothedCount = 12;
    p.jitterStats = { history: new Float32Array(4), idx: 0, count: 4 };
    p.framesSinceJitterUpdate = 999;

    send(p, { type: 'reset' });
    assert.strictEqual(p.smoothedCount, p.TARGET_HEADROOM, 'reset must re-centre smoothedCount on target');
    assert.strictEqual(p.jitterStats, null, 'reset must discard the jitter history');
    assert.strictEqual(p.framesSinceJitterUpdate, 0, 'reset must restart the jitter epoch');
    assert.strictEqual(p.pathCoordinator.lastJitterMs, 0, 'reset must clear the link jitter estimate');

    const q = new HighFidelityPCMPlayer();
    q.pathCoordinator.recordJitter(9.0);
    q.pathCoordinator.recordEpoch(300, 75);
    const degraded = q.pathCoordinator.pqs;
    assert.ok(degraded < 1.0, 'the impaired epoch scored');
    send(q, { command: 'reset-sequence' });
    assert.strictEqual(q.pathCoordinator.lastJitterMs, 0, 'reset-sequence must clear the jitter EWMA');
    assert.strictEqual(q.pathCoordinator.lastLossRate, 0, 'reset-sequence must clear the loss rate');
    // C3/U2: the *score* is deliberately untouched. A stream restart is not
    // evidence that the network improved, and resetting it to 1.0 here would
    // reintroduce the defect this rewrite removed — an unmeasured 1.0 published
    // as a link-quality reading — once per reconnect.
    assert.strictEqual(q.pathCoordinator.pqs, degraded, 'reset-sequence must not restore the score to 1.0');
    assert.strictEqual(q.pathCoordinator.hasReading, true, 'nor discard the fact that it was measured');
    console.log('  reset / reset-sequence clear link history without flattering the score');
}

console.log('✅ All four control messages have live consumers.');
