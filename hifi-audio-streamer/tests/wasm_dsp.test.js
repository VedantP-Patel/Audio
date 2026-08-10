import assert from 'assert';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

console.log('── Running WebAssembly / SIMD DSP Offload Unit Tests ──\n');

const wasmPath = path.join(__dirname, '../src/dsp/lagrange.wasm');
const wasmBytes = fs.readFileSync(wasmPath);

// JS Reference single-point Lagrange calculation
function jsInterpolate6(x_m2, x_m1, x_0, x_p1, x_p2, x_p3, t) {
    const tm1 = t - 1, tm2 = t - 2, tm3 = t - 3, tp1 = t + 1, tp2 = t + 2;
    const w_m2 = -t * tm1 * tm2 * tm3 * tp1 * 0.008333333333333333;
    const w_m1 =  t * tm1 * tm2 * tm3 * tp2 * 0.041666666666666664;
    const w_0  = -tm1 * tm2 * tm3 * tp1 * tp2 * 0.08333333333333333;
    const w_p1 =  t * tm2 * tm3 * tp1 * tp2 * 0.08333333333333333;
    const w_p2 = -t * tm1 * tm3 * tp1 * tp2 * 0.041666666666666664;
    const w_p3 =  t * tm1 * tm2 * tp1 * tp2 * 0.008333333333333333;
    return x_m2 * w_m2 + x_m1 * w_m1 + x_0 * w_0 + x_p1 * w_p1 + x_p2 * w_p2 + x_p3 * w_p3;
}

async function runTests() {
    const { instance } = await WebAssembly.instantiate(wasmBytes);
    const { interpolate6, batch_interpolate, memory } = instance.exports;

    console.log('Test 1: Single sample numerical parity between Wasm f64 and JS reference');
    const tVals = [0.0, 0.1, 0.25, 0.5, 0.732, 0.99];
    const samples = [-0.8, 0.2, 0.9, 0.1, -0.4, 0.3];
    for (const t of tVals) {
        const jsRes = jsInterpolate6(...samples, t);
        const wasmRes = interpolate6(...samples, t);
        const diff = Math.abs(jsRes - wasmRes);
        assert(diff < 1e-14, `Single sample mismatch at t=${t}: JS=${jsRes}, Wasm=${wasmRes}, diff=${diff}`);
    }
    console.log('✔ Single sample numerical parity (< 1e-14) verified.');

    console.log('\nTest 2: Wasm batch_interpolate across ring buffer vs JS reference block loop');
    const BUFFER_SIZE = 1024;
    const bufMask = BUFFER_SIZE - 1;
    const frameCount = 128;
    const gain = 1.0;
    const hasStereo = 1;
    let readIdxFloat = 10.35;
    const readStep = 1.002;

    // Memory layout setup inside Wasm memory
    const ringL_offset = 0;
    const ringR_offset = BUFFER_SIZE * 4;
    const outL_offset = ringR_offset + BUFFER_SIZE * 4;
    const outR_offset = outL_offset + frameCount * 4;

    const memView = new Float32Array(memory.buffer);
    const ringL = new Float32Array(memory.buffer, ringL_offset, BUFFER_SIZE);
    const ringR = new Float32Array(memory.buffer, ringR_offset, BUFFER_SIZE);

    // Populate ring buffer with test signal
    for (let i = 0; i < BUFFER_SIZE; i++) {
        ringL[i] = Math.sin(i * 0.1);
        ringR[i] = Math.cos(i * 0.15);
    }

    // Run Wasm batch interpolation
    const newReadIdxWasm = batch_interpolate(
        ringL_offset, ringR_offset,
        outL_offset, outR_offset,
        bufMask, readIdxFloat, readStep,
        frameCount, gain, hasStereo
    );

    const wasmOutL = new Float32Array(memory.buffer, outL_offset, frameCount);
    const wasmOutR = new Float32Array(memory.buffer, outR_offset, frameCount);

    // Run JS reference loop
    let curIdx = readIdxFloat;
    for (let i = 0; i < frameCount; i++) {
        const idxInt = curIdx | 0;
        const idx0 = idxInt & bufMask;
        const t = curIdx - idxInt;

        const idxM2 = (idx0 - 2 + BUFFER_SIZE) & bufMask;
        const idxM1 = (idx0 - 1 + BUFFER_SIZE) & bufMask;
        const idxP1 = (idx0 + 1) & bufMask;
        const idxP2 = (idx0 + 2) & bufMask;
        const idxP3 = (idx0 + 3) & bufMask;

        const interpL = jsInterpolate6(
            ringL[idxM2], ringL[idxM1], ringL[idx0],
            ringL[idxP1], ringL[idxP2], ringL[idxP3], t
        );
        const interpR = jsInterpolate6(
            ringR[idxM2], ringR[idxM1], ringR[idx0],
            ringR[idxP1], ringR[idxP2], ringR[idxP3], t
        );

        // Check soft limiter (gain = 1.0, values within normal bounds remain unaltered)
        const diffL = Math.abs(interpL - wasmOutL[i]);
        const diffR = Math.abs(interpR - wasmOutR[i]);
        assert(diffL < 1e-6, `Batch L mismatch at index ${i}: JS=${interpL}, Wasm=${wasmOutL[i]}, diff=${diffL}`);
        assert(diffR < 1e-6, `Batch R mismatch at index ${i}: JS=${interpR}, Wasm=${wasmOutR[i]}, diff=${diffR}`);

        curIdx += readStep;
        if (curIdx >= BUFFER_SIZE) curIdx -= BUFFER_SIZE;
    }

    const idxDiff = Math.abs(curIdx - newReadIdxWasm);
    assert(idxDiff < 1e-12, `readIdxFloat update mismatch: JS=${curIdx}, Wasm=${newReadIdxWasm}`);
    console.log('✔ Wasm batch_interpolate block execution & pointer tracking exact match.');

    console.log('\n✅ ALL WASM DSP OFFLOAD UNIT TESTS PASSED!');
}

runTests().catch(err => {
    console.error(err);
    process.exit(1);
});


