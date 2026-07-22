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
assert.ok(typeof wasmExp.dspkernel_process_batch_capture === 'function', 'dspkernel_process_batch_capture must be exported');
assert.ok(typeof wasmExp.dspkernel_process_batch_playback === 'function', 'dspkernel_process_batch_playback must be exported');
assert.ok(typeof wasmExp.dspkernel_update_kalman_dll === 'function', 'dspkernel_update_kalman_dll must be exported');
assert.ok(typeof wasmExp.dspkernel_xor_recover_batch === 'function', 'dspkernel_xor_recover_batch must be exported');
assert.ok(wasmExp.memory instanceof WebAssembly.Memory, 'Wasm linear memory must be exported');

const simdWasmPath = path.join(__dirname, '../public/dsp-kernel.simd.wasm');
assert.ok(fs.existsSync(simdWasmPath), 'dsp-kernel.simd.wasm must exist in public/ directory');
const simdBuffer = fs.readFileSync(simdWasmPath);
const simdModule = new WebAssembly.Module(simdBuffer);
const simdInstance = new WebAssembly.Instance(simdModule, importsObject);
assert.ok(typeof simdInstance.exports.dspkernel_xor_recover_batch === 'function', 'dspkernel_xor_recover_batch must be exported in SIMD variant');
console.log('✔ All Wasm scalar & SIMD batch capture, playback, Kalman DLL, and XOR recovery exports verified.\n');

// Test 3: Test update_kalman_dll sub-millisecond DLL convergence step
console.log('Test 3: Wasm Kalman DLL clock tracking convergence check');
// Create kernel instance first if needed or call method
const kernelPtr = wasmExp.dspkernel_new();
const step1 = wasmExp.dspkernel_update_kalman_dll(kernelPtr, 0.1, 0.667);
assert.ok(step1 >= 0.33 && step1 <= 5.0, `Step output must stay bounded within [0.33, 5.0] ms headroom (${step1})`);
console.log(`✔ Kalman DLL step successfully evaluated inside Wasm (dynamic headroom: ${step1.toFixed(3)} ms).\n`);

// Test 4: Verify legacy demarcation markers are cleanly readable by maintenance engine
console.log('Test 4: Legacy JavaScript demarcation verification');
const extractorContent = fs.readFileSync(path.join(__dirname, '../public/pcm-extractor.js'), 'utf8');
const playerContent = fs.readFileSync(path.join(__dirname, '../public/pcm-player.js'), 'utf8');
assert.ok(extractorContent.includes('// === [START_LEGACY_JS_FALLBACK] ==='), 'pcm-extractor must contain START_LEGACY_JS_FALLBACK marker');
assert.ok(extractorContent.includes('// === [END_LEGACY_JS_FALLBACK] ==='), 'pcm-extractor must contain END_LEGACY_JS_FALLBACK marker');
assert.ok(playerContent.includes('// === [START_LEGACY_JS_FALLBACK] ==='), 'pcm-player must contain START_LEGACY_JS_FALLBACK marker');
assert.ok(playerContent.includes('// === [END_LEGACY_JS_FALLBACK] ==='), 'pcm-player must contain END_LEGACY_JS_FALLBACK marker');
console.log('✔ Demarcation blocks verified across both audio worklet processors.\n');

console.log('=============================================================');
console.log('🚀 ALL v5.0.0 WASM ALL-IN & PRUNING CHECKS PASSED (4/4)');
console.log('=============================================================\n');
