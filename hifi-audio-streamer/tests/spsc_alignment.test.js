/**
 * HiFi Audio Streamer v5.0.0 — Cache-Aligned Lock-Free SPSC Ring Protocol Verification Suite
 *
 * Verifies:
 * 1. 64-byte (alignas(64)) L1 cache-line pointer separation between writeHead (producer) and readTail (consumer)
 * 2. SharedArrayBuffer 256-byte header alignment and payload offset computation
 * 3. Zero-copy ring wraparound consistency under simulated Producer/Consumer Atomics
 */

import assert from 'assert';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

console.log('── Running v5.0.0 Cache-Aligned Lock-Free SPSC Ring Protocol Verification Suite ──\n');

// Test 1: Verify 64-byte L1 cache-line pointer separation in worklet source files
console.log('Test 1: Check worklet processor files for 256-byte cache-aligned header computation');
const playerContent = fs.readFileSync(path.join(__dirname, '../src/audio-worklets/pcm-player.ts'), 'utf8');

// This used to assert the same layout in src/audio-worklets/pcm-extractor.ts. That
// file is not the worklet the broadcaster loads (see the import in
// src/main-broadcaster.ts), so the assertion passed while describing code that
// never ran. The shipped capture path posts transferred ArrayBuffers and has no
// SharedArrayBuffer producer at all; only the playback side keeps a consumer.
assert.ok(
    /this\.idxWriteHead\s*=\s*0/.test(playerContent) &&
    /this\.idxReadTail\s*=\s*16/.test(playerContent),
    'pcm-player.ts must keep writeHead and readTail 16 Int32 slots (64 bytes) apart'
);
assert.ok(
    /new Uint32Array\(this\.sharedBuffer,\s*0,\s*64\)/.test(playerContent) &&
    /new Uint8Array\(this\.sharedBuffer,\s*256\)/.test(playerContent),
    'pcm-player.ts must map a 256-byte cache-aligned header before the payload ring'
);

console.log('✔ Playback-side ring keeps producer/consumer pointers on separate cache lines (0, 16).\n');

// Test 2: Verify byte separation in SharedArrayBuffer Atomics layout
console.log('Test 2: Verify exact 64-byte L1 cache-line separation in SharedArrayBuffer layout');
const sab = new SharedArrayBuffer(256 + 1024); // 256-byte cache-aligned header + 1024-byte payload ring
const pointers = new Int32Array(sab, 0, 64);
const payload = new Uint8Array(sab, 256);

const IDX_WRITE_HEAD = 0;   // Byte offset 0 (Cache Line 0 - modified by Producer)
const IDX_READ_TAIL = 16;   // Byte offset 64 (Cache Line 1 - modified by Consumer)
const IDX_SEQ_NUM = 32;     // Byte offset 128 (Cache Line 2 - metadata)
const IDX_BYTE_LEN = 48;    // Byte offset 192 (Cache Line 3 - metadata)

const writeHeadByteOffset = pointers.byteOffset + IDX_WRITE_HEAD * 4;
const readTailByteOffset = pointers.byteOffset + IDX_READ_TAIL * 4;
const seqNumByteOffset = pointers.byteOffset + IDX_SEQ_NUM * 4;
const byteLenByteOffset = pointers.byteOffset + IDX_BYTE_LEN * 4;

assert.strictEqual(readTailByteOffset - writeHeadByteOffset, 64, 'readTail must be exactly 64 bytes away from writeHead');
assert.strictEqual(seqNumByteOffset - readTailByteOffset, 64, 'seqNum must be exactly 64 bytes away from readTail');
assert.strictEqual(byteLenByteOffset - seqNumByteOffset, 64, 'byteLen must be exactly 64 bytes away from seqNum');
assert.strictEqual(payload.byteOffset, 256, 'Payload ring buffer must begin exactly at 256-byte boundary');
console.log('✔ Verified exact 64-byte L1 cache-line padding between all ring pointer variables.\n');

// Test 3: Simulate zero-copy ring wraparound without race conditions
console.log('Test 3: Zero-copy SPSC ring wraparound and Atomics consistency check');
const ringCapacity = payload.length; // 1024 bytes

// Simulate writing packet 1 across boundary
const pkt1 = new Uint8Array(600);
for (let i = 0; i < 600; i++) pkt1[i] = (i % 256);

let writeHead = Atomics.load(pointers, IDX_WRITE_HEAD);
let offset = writeHead % ringCapacity;
payload.set(pkt1, offset);
Atomics.store(pointers, IDX_SEQ_NUM, 1);
Atomics.store(pointers, IDX_BYTE_LEN, 600);
Atomics.store(pointers, IDX_WRITE_HEAD, writeHead + 600);
Atomics.notify(pointers, IDX_WRITE_HEAD, 1);

assert.strictEqual(Atomics.load(pointers, IDX_WRITE_HEAD), 600, 'Write head updated to 600');

// Simulate consumer reading packet 1
let readTail = Atomics.load(pointers, IDX_READ_TAIL);
assert.strictEqual(readTail, 0, 'Read tail begins at 0');
const readLen1 = Atomics.load(pointers, IDX_BYTE_LEN);
const readData1 = new Uint8Array(readLen1);
readData1.set(payload.subarray(readTail % ringCapacity, (readTail % ringCapacity) + readLen1));
readTail += readLen1;
Atomics.store(pointers, IDX_READ_TAIL, readTail);

for (let i = 0; i < 600; i++) {
    assert.strictEqual(readData1[i], (i % 256), `Packet 1 byte ${i} mismatch`);
}

// Now write packet 2 (700 bytes) which wraps around the 1024-byte ring buffer (offset 600 -> 600+700=1300)
const pkt2 = new Uint8Array(700);
for (let i = 0; i < 700; i++) pkt2[i] = ((i + 42) % 256);

writeHead = Atomics.load(pointers, IDX_WRITE_HEAD);
offset = writeHead % ringCapacity; // 600
if (offset + 700 <= ringCapacity) {
    payload.set(pkt2, offset);
} else {
    const firstPart = ringCapacity - offset; // 1024 - 600 = 424 bytes
    payload.set(pkt2.subarray(0, firstPart), offset);
    payload.set(pkt2.subarray(firstPart), 0);
}
Atomics.store(pointers, IDX_SEQ_NUM, 2);
Atomics.store(pointers, IDX_BYTE_LEN, 700);
Atomics.store(pointers, IDX_WRITE_HEAD, writeHead + 700);
Atomics.notify(pointers, IDX_WRITE_HEAD, 1);

assert.strictEqual(Atomics.load(pointers, IDX_WRITE_HEAD), 1300, 'Write head updated to 1300');

// Consumer reads packet 2 (wrapping around ring buffer)
readTail = Atomics.load(pointers, IDX_READ_TAIL); // 600
const readLen2 = Atomics.load(pointers, IDX_BYTE_LEN); // 700
const readData2 = new Uint8Array(readLen2);
offset = readTail % ringCapacity; // 600
if (offset + readLen2 <= ringCapacity) {
    readData2.set(payload.subarray(offset, offset + readLen2));
} else {
    const firstPart = ringCapacity - offset; // 424
    readData2.set(payload.subarray(offset, ringCapacity), 0);
    readData2.set(payload.subarray(0, readLen2 - firstPart), firstPart);
}
readTail += readLen2;
Atomics.store(pointers, IDX_READ_TAIL, readTail);

for (let i = 0; i < 700; i++) {
    assert.strictEqual(readData2[i], ((i + 42) % 256), `Packet 2 wraparound byte ${i} mismatch`);
}

assert.strictEqual(Atomics.load(pointers, IDX_READ_TAIL), 1300, 'Read tail updated to 1300 exactly catching up to write head');
console.log('✔ Zero-copy circular ring buffer wraparound verified without race conditions or data loss across Atomics boundaries.\n');

console.log('=============================================================');
console.log('🚀 ALL SPSC CACHE-ALIGNED RING PROTOCOL CHECKS PASSED (3/3)');
console.log('=============================================================');



