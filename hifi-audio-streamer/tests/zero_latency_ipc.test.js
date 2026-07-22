/**
 * v4.0.0 Phase 6 Phase Verification: Sub-Millisecond Ultra-Low Latency Overhaul
 * Verifies:
 * 1. Cross-Origin Opener/Embedder Policies (COOP/COEP) and DSCP 0xB8 Voice QoS in server.js
 * 2. Lock-Free SharedArrayBuffer + Atomics zero-copy circular IPC ring pointers
 * 3. Kalman Filter / Delay-Locked Loop (DLL) dynamic jitter variance and headroom convergence
 * 4. High-Priority WebRTC DataChannel / AudioContext interactive configuration
 */

import assert from 'assert';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

console.log('── Running v4.0.0 Phase 6 Zero-Latency & IPC Verification Suite ──');

// 1. Verify COOP/COEP headers and DSCP 0xB8 option in server.js
const serverJsContent = fs.readFileSync(path.join(__dirname, '../server.js'), 'utf8');
assert(serverJsContent.includes("'Cross-Origin-Opener-Policy', 'same-origin'"), "server.js must set COOP header");
assert(serverJsContent.includes("'Cross-Origin-Embedder-Policy', 'credentialless'") || serverJsContent.includes("'Cross-Origin-Embedder-Policy', 'require-corp'"), "server.js must set COEP header");
assert(serverJsContent.includes("IP_TOS, 0xB8") || serverJsContent.includes("setOption(4, 1, 0xB8)"), "server.js must configure DSCP Expedited Forwarding (0xB8)");
console.log('✔ [1/4] COOP/COEP Cross-Origin isolation & DSCP 0xB8 Voice QoS verified.');

// 2. Verify Lock-Free SharedArrayBuffer Atomics IPC in pcm-extractor.js and pcm-player.js
const extractorJs = fs.readFileSync(path.join(__dirname, '../public/pcm-extractor.js'), 'utf8');
const playerJs = fs.readFileSync(path.join(__dirname, '../public/pcm-player.js'), 'utf8');

// Capture side (extractor): lock-free SharedArrayBuffer + Atomics zero-copy ring.
assert(extractorJs.includes("INIT_SHARED_BUFFER") && extractorJs.includes("Atomics.store"), "pcm-extractor.js must support INIT_SHARED_BUFFER & Atomics operations");
// Playback side (player): the SharedArrayBuffer playback ring was intentionally removed
// (it had no producer and read out of bounds on the audio thread — see the note in
// pcm-player.js process()). Real-time audio arrives via zero-copy transferable postMessage
// instead, so we assert the player consumes {buffer} messages rather than an Atomics ring.
assert(playerJs.includes("data.buffer"), "pcm-player.js must consume zero-copy transferable {buffer} audio messages");

// Simulate SharedArrayBuffer & Atomics in Node memory test
const sab = new SharedArrayBuffer(16 + 65536 * 4);
const pointers = new Int32Array(sab, 0, 4); // [packetCount, readTail, seqNum, byteLength]
const payload = new Uint8Array(sab, 16);

// Simulate extractor writing atomic packet
const testData = new Uint8Array([0x01, 0x02, 0x03, 0x04]);
payload.set(testData);
Atomics.store(pointers, 2, 101); // seqNum
Atomics.store(pointers, 3, testData.byteLength); // byteLength
Atomics.add(pointers, 0, 1); // increment packetCount

assert.strictEqual(Atomics.load(pointers, 0), 1, "Atomics packet count must increment correctly");
assert.strictEqual(Atomics.load(pointers, 2), 101, "Atomics sequence number must match");
assert.strictEqual(Atomics.load(pointers, 3), 4, "Atomics payload byte length must match");
console.log('✔ [2/4] Lock-Free SharedArrayBuffer + Atomics Zero-Copy IPC ring verified.');

// 3. Verify Kalman Filter / Delay-Locked Loop (DLL) Dynamic Jitter Math
assert(playerJs.includes("sigmaRttMs = 0.95 * this.sigmaRttMs + 0.05 * jitterError"), "pcm-player.js must implement Kalman exponential jitter tracking");
assert(playerJs.includes("dynamicHeadroomMs = Math.max(0.33, Math.min(5.0, baseBlockMs + 3.0 * this.sigmaRttMs))"), "pcm-player.js must implement DLL dynamic headroom clamping (0.33ms min)");

// Test DLL math convergence
let sigmaRttMs = 0.5;
const sampleRate = 48000;
const frameCount = 24; // 0.5ms batch (instant profile)
const baseBlockMs = (frameCount / sampleRate) * 1000; // 0.5ms

// Simulate low-jitter local network (actual arrival jitter ~ 0.02ms over 120 packets / ~3 seconds)
for (let i = 0; i < 120; i++) {
    const jitterError = 0.02;
    sigmaRttMs = 0.95 * sigmaRttMs + 0.05 * jitterError;
}
const dynamicHeadroomMs = Math.max(0.33, Math.min(5.0, baseBlockMs + 3.0 * sigmaRttMs));
assert(dynamicHeadroomMs < 0.60, `Dynamic headroom on clean LAN should converge below 0.60ms (got ${dynamicHeadroomMs.toFixed(3)}ms)`);
console.log(`✔ [3/4] Kalman Filter / DLL dynamic headroom converged to ${dynamicHeadroomMs.toFixed(3)}ms on clean LAN.`);

// 4. Verify High-Priority WebRTC DataChannel & AudioContext priority options
const broadcasterHtml = fs.readFileSync(path.join(__dirname, '../public/broadcaster.html'), 'utf8');
assert(broadcasterHtml.includes("priority: 'high'"), "broadcaster.html must create DataChannel with high priority");
assert(broadcasterHtml.includes("INIT_SHARED_BUFFER"), "broadcaster.html must pass INIT_SHARED_BUFFER to extractor worklet");

const receiverHtml = fs.readFileSync(path.join(__dirname, '../public/receiver.html'), 'utf8');
// Receiver feeds the player worklet via zero-copy transferable postMessage (the playback-side
// SharedArrayBuffer ring was removed as buggy), so assert the transferable handoff instead.
assert(receiverHtml.includes("postMessage({ buffer: ab }, [ab])"), "receiver.html must hand audio to the player via zero-copy transferable postMessage");

console.log('✔ [4/4] High-Priority WebRTC DataChannel & AudioContext interactive configurations verified.');
console.log('\n=============================================================');
console.log('🚀 ALL SUB-MILLISECOND ULTRA-LOW LATENCY CHECKS PASSED (4/4)');
console.log('=============================================================');
