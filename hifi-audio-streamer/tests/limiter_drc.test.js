import assert from 'node:assert';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { initSync, DspKernel } from '../public/dsp-kernel.mjs';

const __dirname = dirname(fileURLToPath(import.meta.url));

console.log('── Running Limiter & Soft-Knee DRC Unit Tests ──');

const wasmBytes = readFileSync(join(__dirname, '../public/dsp-kernel.wasm'));
const wasm = initSync({ module: wasmBytes });

// Test 1: Limiter initialization & baseline gain
const kernel = new DspKernel(1024);
assert.strictEqual(typeof kernel.get_limiter_gain_db, 'function', 'get_limiter_gain_db export missing');
assert.strictEqual(typeof kernel.get_true_peak_db, 'function', 'get_true_peak_db export missing');

const baselineGainDb = kernel.get_limiter_gain_db();
assert.ok(Math.abs(baselineGainDb) < 1e-3, `Baseline limiter gain should be 0 dB, got ${baselineGainDb}`);
console.log('✔ [1/3] Limiter initialization baseline 0 dB verified.');

// Test 2: Over-unity signal limiting
const writePtrL = kernel.get_ring_l_ptr();
const writePtrR = kernel.get_ring_r_ptr();

const viewL = new Float32Array(wasm.memory.buffer, writePtrL, 1024);
const viewR = new Float32Array(wasm.memory.buffer, writePtrR, 1024);

// Fill with +3 dBFS signal (amplitude 1.414)
for (let i = 0; i < 512; i++) {
  viewL[i] = 1.414;
  viewR[i] = 1.414;
}

kernel.process_batch_capture(256, true);
const dbPeak2 = kernel.process_batch_capture(256, true);
const gainDb = kernel.get_limiter_gain_db();

assert.ok(gainDb < -2.0, `Limiter gain reduction active, got ${gainDb} dB`);
assert.ok(dbPeak2 <= 0.05, `Output peak capped under 0 dBFS ceiling, got ${dbPeak2} dBFS`);
console.log(`✔ [2/3] Soft-knee peak limiter attenuated +3 dBFS signal by ${gainDb.toFixed(2)} dB down to ${dbPeak2.toFixed(2)} dBFS.`);

// Test 3: Bit-perfect pass-through when limiter is OFF (false)
const kernelBitPerfect = new DspKernel(1024);
const ptrL2 = kernelBitPerfect.get_ring_l_ptr();
const ptrR2 = kernelBitPerfect.get_ring_r_ptr();
const viewL2 = new Float32Array(wasm.memory.buffer, ptrL2, 1024);
const viewR2 = new Float32Array(wasm.memory.buffer, ptrR2, 1024);

for (let i = 0; i < 256; i++) {
  viewL2[i] = 0.5;
  viewR2[i] = -0.5;
}

kernelBitPerfect.process_batch_capture(256, false);
const viewL2Post = new Float32Array(wasm.memory.buffer, ptrL2, 1024);

assert.strictEqual(viewL2Post[0], 0.5, 'Limiter OFF preserves bit-perfect sample values');
console.log('✔ [3/3] Bit-perfect pass-through verified when limiter is OFF.');

console.log('=============================================================');
console.log('🚀 ALL LIMITER & SOFT-KNEE DRC TESTS PASSED (3/3)');
console.log('=============================================================');


