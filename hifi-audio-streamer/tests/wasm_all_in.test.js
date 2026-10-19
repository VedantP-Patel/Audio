/**
 * HiFi Audio Streamer v5.0.0 — All-In-One Wasm DSP & Rust Architecture Verification Suite
 */

import fs from 'fs';
import path from 'path';
import assert from 'assert';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

console.log('── Running v5.0.0 All-In-One Wasm DSP & Pruning Verification Suite ──\n');

// Test 1: Verify dsp-kernel.wasm exists in both public/ and src/dsp/ paths
console.log('Test 1: WebAssembly binary distribution paths verification');
const publicWasmPath = path.join(__dirname, '../public/dsp-kernel.wasm');
const srcWasmPath = path.join(__dirname, '../src/dsp/dsp-kernel.wasm');
assert.ok(fs.existsSync(publicWasmPath), 'dsp-kernel.wasm must exist in public/ directory');
assert.ok(fs.existsSync(srcWasmPath), 'dsp-kernel.wasm must exist in src/dsp/ directory');
const publicSize = fs.statSync(publicWasmPath).size;
assert.ok(publicSize > 1000, `dsp-kernel.wasm must be valid binary size (found ${publicSize} bytes)`);
console.log(`✔ Verified dsp-kernel.wasm distribution (${publicSize} bytes in both targets).\n`);

// Test 2: Verify Wasm exports and batch execution
console.log('Test 2: WebAssembly batch functions & Kalman DLL export verification');
const wasmBuffer = fs.readFileSync(publicWasmPath);
const wasmModule = new WebAssembly.Module(wasmBuffer);
const importsObject = {};
WebAssembly.Module.imports(wasmModule).forEach(imp => {
    if (!importsObject[imp.module]) importsObject[imp.module] = {};
    importsObject[imp.module][imp.name] = () => {};
});
const wasmInstance = new WebAssembly.Instance(wasmModule, importsObject);
const wasmExp = wasmInstance.exports;
assert.ok(typeof wasmExp.fatkernel_push_packet === 'function', 'fatkernel_push_packet must be exported');
assert.ok(typeof wasmExp.fatkernel_read_audio_block === 'function', 'fatkernel_read_audio_block must be exported');


assert.ok(wasmExp.memory instanceof WebAssembly.Memory, 'Wasm linear memory must be exported');

const simdWasmPath = path.join(__dirname, '../public/dsp-kernel.simd.wasm');
assert.ok(fs.existsSync(simdWasmPath), 'dsp-kernel.simd.wasm must exist in public/ directory');
const simdBuffer = fs.readFileSync(simdWasmPath);
const simdModule = new WebAssembly.Module(simdBuffer);
const simdInstance = new WebAssembly.Instance(simdModule, importsObject);

// The SIMD bundle used to be instantiated and then never looked at, so a build that
// emitted it without the kernel would ship silently to every browser advertising
// simd128 — which is most of them. It has to carry the same surface as the baseline.
for (const fn of [
    'fatkernel_new',
    'fatkernel_push_packet',
    'fatkernel_read_audio_block',
    'fatkernel_get_concealed_frames',
]) {
    assert.ok(typeof simdInstance.exports[fn] === 'function',
        `${fn} must be exported from the SIMD bundle as well as the baseline`);
    assert.ok(typeof wasmExp[fn] === 'function', `${fn} must be exported from the baseline bundle`);
}
// C6/M7: `xor_recover_batch` and `simd_xor_recover_batch` were asserted here. Both are
// deleted — an XOR parity reconstructor with no TypeScript caller, and no parity stream
// to reconstruct from since S0-2 removed it from the sender. Concealment
// (`fatkernel_get_concealed_frames`, above) is what stands in for a lost packet now.
console.log('✔ Baseline and SIMD bundles export the same capture, playback, DLL and PLC surface.\n');

// Test 3: the FatKernel constructor really runs inside Wasm and returns a live handle.
//
// This step used to declare `const step1 = 1.0` and then assert that 1.0 was within
// [0.33, 5.0] — a tautology that would have passed with the kernel export missing.
console.log('Test 3: Wasm FatKernel instantiation and DLL export surface');
const kernelPtr = wasmExp.fatkernel_new(65536);
assert.ok(Number.isInteger(kernelPtr) && kernelPtr > 0,
    `fatkernel_new must return a live pointer into linear memory (got ${kernelPtr})`);
for (const fn of [
    'fatkernel_get_buffered_samples',
    'fatkernel_get_dropped_packets',
    'fatkernel_get_underruns',
    'fatkernel_set_crypto_key',
]) {
    assert.ok(typeof wasmExp[fn] === 'function', `${fn} must be exported`);
}
assert.strictEqual(wasmExp.fatkernel_get_dropped_packets(kernelPtr), 0,
    'a fresh kernel has dropped nothing');
assert.strictEqual(wasmExp.fatkernel_get_underruns(kernelPtr), 0,
    'a fresh kernel has underrun nothing');
console.log(`✔ FatKernel instantiated inside Wasm at ptr ${kernelPtr}; DLL/metrics exports present.\n`);

// Test 4: the worklets that actually ship carry no legacy JavaScript DSP fallback.
//
// This used to grep src/audio-worklets/pcm-extractor.ts for a maintenance marker —
// a file the broadcaster does not load, so the check described dead code and would
// have passed even if the live worklet had a full scalar fallback in it. Assert the
// real property instead: the shipped capture worklet does its quantisation, dither
// and packetisation in Wasm, with no JS sample loop.
console.log('Test 4: shipped worklets contain no JavaScript DSP fallback');
const extractorContent = fs.readFileSync(path.join(__dirname, '../src/audio/PCMExtractorWorklet.ts'), 'utf8');
const playerContent = fs.readFileSync(path.join(__dirname, '../src/audio-worklets/pcm-player.ts'), 'utf8');
assert.ok(/kernel\.process_block\(/.test(extractorContent),
    'the capture worklet must delegate the whole block to the Wasm kernel');
assert.ok(!/START_LEGACY_JS_FALLBACK/.test(extractorContent),
    'the capture worklet must not carry a legacy JS fallback block');
assert.ok(!/Math\.round\([^)]*32767/.test(extractorContent) && !/8388607/.test(extractorContent),
    'sample quantisation must live in Wasm, not in the worklet');
assert.ok(/fatKernel/.test(playerContent),
    'the playback worklet must drive the Wasm FatKernel');

console.log('✔ Demarcation & pruning verification passed across both audio worklet processors.\n');

console.log('=============================================================');
console.log('🚀 ALL v5.0.0 WASM ALL-IN & PRUNING CHECKS PASSED (4/4)');
console.log('=============================================================\n');



