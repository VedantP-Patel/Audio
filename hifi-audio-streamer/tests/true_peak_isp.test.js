/**
 * True-Peak (Inter-Sample Peak) detector verification.
 *
 * Proves the v5.0.0 DSP kernel performs genuine 4x polyphase oversampling for
 * inter-sample peak detection — NOT the old `abs * 1.05` placeholder, which added a
 * fixed +0.42 dB to every sample regardless of waveform.
 *
 * Two discriminating cases:
 *   1. DC / constant input  -> a real oversampler reconstructs a constant (≈0 dB
 *      overshoot); the old fake always reported +0.42 dB.
 *   2. fs/4 square (±A,±A)  -> band-limited reconstruction genuinely overshoots the
 *      discrete sample peak by several dB; the old fake still reported only +0.42 dB.
 */

import fs from 'fs';
import path from 'path';
import assert from 'assert';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

console.log('── Running True-Peak (ISP) 4x Oversampling Verification ──\n');

const wasmBuffer = fs.readFileSync(path.join(__dirname, '../public/dsp-kernel.wasm'));
const wasmModule = new WebAssembly.Module(wasmBuffer);
const importsObject = {};
WebAssembly.Module.imports(wasmModule).forEach(imp => {
    if (!importsObject[imp.module]) importsObject[imp.module] = {};
    importsObject[imp.module][imp.name] = () => {};
});
const w = new WebAssembly.Instance(wasmModule, importsObject).exports;

const CAP = 16384;
// Enough frames for the peak-hold release (~2000-sample time constant) to decay the
// unavoidable startup transient in the detector's own zero-initialized history buffer,
// leaving the steady-state inter-sample peak.
const FRAMES = 12000;

// Feed a per-channel sample pattern through process_batch_capture and return the
// reported true-peak in dB. Fresh kernel each call so peak-hold state is clean.
function measureTruePeakDb(pattern, frames) {
    const ptr = w.dspkernel_new(CAP);
    const lPtr = w.dspkernel_get_ring_l_ptr(ptr);
    const rPtr = w.dspkernel_get_ring_r_ptr(ptr);
    const ringL = new Float32Array(w.memory.buffer, lPtr, CAP);
    const ringR = new Float32Array(w.memory.buffer, rPtr, CAP);
    // Fill the ENTIRE ring with the (periodic/constant) pattern so the FIR history never
    // reads leftover zeros — otherwise the zero->signal edge injects a real Gibbs overshoot
    // that would confound the steady-state measurement we actually want here.
    for (let i = 0; i < CAP; i++) {
        const v = pattern(i);
        ringL[i] = v;
        ringR[i] = v;
    }
    w.dspkernel_set_write_idx(ptr, 0);
    // apply_limiter = true: the ISP detector runs only on this path. With test amplitudes
    // (A=0.5) the reconstructed ISP stays below the 0.995 ceiling, so limiter gain remains
    // ~1.0 and does not gain-reduce the signal — we read the genuine measured true-peak.
    w.dspkernel_process_batch_capture(ptr, frames, 1);
    return w.dspkernel_get_true_peak_db(ptr);
}

const dbToLin = db => Math.pow(10, db / 20);

// Case 1: constant DC at 0.5 (sample peak = 0.5 => -6.02 dBFS).
console.log('Test 1: DC input must NOT report a fixed inter-sample overshoot');
const A_DC = 0.5;
const dcDb = measureTruePeakDb(() => A_DC, FRAMES);
const dcOvershootDb = dcDb - 20 * Math.log10(A_DC);
console.log(`  DC true-peak: ${dcDb.toFixed(3)} dB, overshoot over sample peak: ${dcOvershootDb.toFixed(3)} dB`);
// Real oversampler: ~0 dB. Old abs*1.05 fake: +0.42 dB. Assert well under the fake.
assert.ok(dcOvershootDb < 0.2,
    `DC overshoot must be ~0 dB (got ${dcOvershootDb.toFixed(3)} dB) — a fixed +0.42 dB means the placeholder abs*1.05 is still in place`);
console.log('✔ DC reconstructs flat — no spurious fixed overshoot.\n');

// Case 2: fs/4 square wave (+A,+A,-A,-A,...) genuinely overshoots on reconstruction.
console.log('Test 2: fs/4 square must show real inter-sample overshoot');
const A_SQ = 0.5;
const sqDb = measureTruePeakDb(i => (Math.floor(i / 2) % 2 === 0 ? A_SQ : -A_SQ), FRAMES);
const sqOvershootDb = sqDb - 20 * Math.log10(A_SQ);
console.log(`  fs/4 true-peak: ${sqDb.toFixed(3)} dB, overshoot over sample peak: ${sqOvershootDb.toFixed(3)} dB (linear x${(dbToLin(sqOvershootDb)).toFixed(3)})`);
// Real 4x oversampling of an fs/4 square overshoots by ~2-3 dB. The old fake gave only +0.42 dB.
assert.ok(sqOvershootDb > 1.0,
    `fs/4 inter-sample overshoot must exceed +1 dB (got ${sqOvershootDb.toFixed(3)} dB) — the placeholder abs*1.05 only ever produced +0.42 dB`);
console.log('✔ fs/4 square shows genuine inter-sample overshoot (real 4x polyphase reconstruction).\n');

// Case 3: true peak must never fall below the discrete sample peak.
console.log('Test 3: true-peak is never below the discrete sample peak');
assert.ok(sqDb >= 20 * Math.log10(A_SQ) - 1e-3, 'true-peak must be >= discrete sample peak');
console.log('✔ True-peak bound holds.\n');

console.log('=============================================================');
console.log('🚀 ALL TRUE-PEAK ISP 4x OVERSAMPLING CHECKS PASSED (3/3)');
console.log('=============================================================\n');


