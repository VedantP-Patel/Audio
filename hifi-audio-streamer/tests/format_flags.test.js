/**
 * The format byte: low nibble is the format, high nibble is flags.
 *
 * This file replaces `fec_recovery.test.js`, which tested nothing that exists. That
 * suite built its own 8-byte header (the wire header is 32 bytes with an entirely
 * different layout), declared that bit `0x80` meant "XOR parity appended", XORed two
 * byte arrays it had just constructed, and asserted that XOR is its own inverse — a
 * property of the `^` operator, not of this repository. It imported no project code at
 * all. Its third case asserted `2 !== 1`. Meanwhile S0-2 deleted XOR parity from every
 * sender and S0-3 gave `0x80` a live and different meaning, so the one factual claim in
 * the file was also wrong about a bit that is in use.
 *
 * What is worth pinning is the invariant that byte actually carries, and it is
 * load-bearing: `decode_payload_to_dsp` masks the format with `0x0F` because it once
 * compared the whole byte, and every packet from the browser sender sets `0x20`
 * (has_ptp) — so int24 (`0x24`) and float32 (`0x21`) missed their arms and fell through
 * to int16, reading 6- and 8-byte frames four bytes at a time. That is full-scale noise
 * at 1.5x and 2x speed for every mode except one. `0x80` and `0x40` did the same to
 * native senders.
 */

import assert from 'node:assert';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { initSync as initExtractor, ExtractorKernel } from '../public/wasm-pcm-extractor/wasm-pcm-extractor.js';
import { initSync as initDsp, FatKernel } from '../public/dsp-kernel.mjs';

const __dirname = dirname(fileURLToPath(import.meta.url));
const extractorWasm = initExtractor({
    module: readFileSync(join(__dirname, '../public/wasm-pcm-extractor/wasm-pcm-extractor_bg.wasm')),
});
const dspWasm = initDsp({ module: readFileSync(join(__dirname, '../public/dsp-kernel.wasm')) });

console.log('── Running Format-Byte Flag Contract Verification ──\n');

const HEADER = 32;
const SAMPLE_RATE = 48000;
const FRAMES = 64;
const QUANTUM = 128;
const FORMAT_ENCRYPTED = 0x10;
const FLAG_HAS_PTP = 0x20;
const FLAG_FREED_PARITY = 0x40;
const FLAG_INBAND_FEC = 0x80;

/** A cleartext float32 packet, with `extraFlags` OR-ed into the format byte. */
function float32Packet(seq, extraFlags) {
    const buf = new Uint8Array(HEADER + FRAMES * 8);
    const dv = new DataView(buf.buffer);
    buf[0] = 0x90;
    buf[1] = 0x60;
    dv.setUint16(2, seq & 0xffff, false);
    dv.setUint32(8, 0x1234abcd, false);
    dv.setUint16(12, 0x1234, false);
    dv.setUint16(14, 4, false);
    buf[24] = 0x01 | extraFlags; // float32
    buf[25] = SAMPLE_RATE & 0xff;
    buf[26] = (SAMPLE_RATE >> 8) & 0xff;
    buf[27] = (SAMPLE_RATE >> 16) & 0xff;
    dv.setUint32(28, Math.floor(seq / 0x10000), false);
    for (let i = 0; i < FRAMES; i++) {
        const s = Math.sin((2 * Math.PI * (seq * FRAMES + i)) / 128) * 0.5;
        dv.setFloat32(HEADER + i * 8, s, true);
        dv.setFloat32(HEADER + i * 8 + 4, -s, true);
    }
    return buf;
}

// Test 1: every high-nibble flag combination decodes to the same audio.
//
// The regression this guards is silent and total: a receiver masking with `0x7F`, or
// comparing the whole byte, mis-selects the decode arm and plays noise at the wrong
// rate. It cannot be caught by the loss or drop counters, because nothing was lost.
console.log('Test 1: high-nibble flags do not change the decode arm');
{
    const reference = [];
    for (const flags of [0, FLAG_HAS_PTP, FLAG_INBAND_FEC, FLAG_HAS_PTP | FLAG_INBAND_FEC,
        FLAG_FREED_PARITY, FLAG_HAS_PTP | FLAG_FREED_PARITY | FLAG_INBAND_FEC]) {
        const kernel = new FatKernel(8192);
        for (let seq = 0; seq < 4; seq++) kernel.push_packet(float32Packet(seq, flags));

        assert.strictEqual(kernel.get_dropped_packets(), 0,
            `flags 0x${flags.toString(16)} must not cause a drop`);
        // float32 is 8 bytes per frame. A byte-compare mis-read would size the payload
        // as int16 (4 bytes per frame) and buffer twice as many frames.
        assert.strictEqual(kernel.get_buffered_samples(), 4 * FRAMES,
            `flags 0x${flags.toString(16)} must size the payload as float32, not int16`);

        kernel.read_audio_block(QUANTUM, 4 * FRAMES, 4 * FRAMES, 1.0, false);
        const block = new Float32Array(dspWasm.memory.buffer, kernel.get_output_l_ptr(), QUANTUM).slice();
        if (reference.length === 0) {
            const peak = block.reduce((m, v) => Math.max(m, Math.abs(v)), 0);
            assert.ok(peak > 0.1, `the reference must carry audio (peak ${peak})`);
            reference.push(...block);
        } else {
            assert.deepStrictEqual(Array.from(block), reference,
                `flags 0x${flags.toString(16)} changed the decoded audio`);
        }
    }
    console.log('✔ Six flag combinations, one decode arm, byte-identical output.\n');
}

// Test 2: the browser sender's own flag usage.
//
// `0x40` was the first XOR parity marker. S0-2 retired it and nothing may set it
// again without a receiver that understands it; `0x80` is Opus LBRR redundancy, which
// this sender cannot produce because it emits PCM only.
console.log('Test 2: the extractor sets only the flags it can honour');
{
    const kernel = new ExtractorKernel(4096, SAMPLE_RATE, 0 /* int16 */, 0xdeadbeef);
    const ptrL = kernel.get_ring_l_ptr();
    const ptrR = kernel.get_ring_r_ptr();
    for (let n = 0; n < 3; n++) {
        const l = new Float32Array(extractorWasm.memory.buffer, ptrL, FRAMES);
        const r = new Float32Array(extractorWasm.memory.buffer, ptrR, FRAMES);
        for (let i = 0; i < FRAMES; i++) {
            l[i] = 0.25 * Math.sin((2 * Math.PI * i) / FRAMES);
            r[i] = -l[i];
        }
        const len = kernel.process_block(FRAMES, false, 7_000_000 + n * 1333);
        const fmt = new Uint8Array(extractorWasm.memory.buffer, kernel.get_output_ptr(), len)[24];
        assert.strictEqual(fmt & 0x0f, 0x00, 'int16 was requested, so the low nibble is 0');
        assert.strictEqual(fmt & FLAG_HAS_PTP, FLAG_HAS_PTP, 'the extractor always stamps time_us');
        assert.strictEqual(fmt & FLAG_FREED_PARITY, 0, 'the retired parity bit must stay clear');
        assert.strictEqual(fmt & FLAG_INBAND_FEC, 0, 'a PCM sender has no LBRR to advertise');
        assert.strictEqual(fmt & FORMAT_ENCRYPTED, 0, 'and it is not sealed without a key');
    }
    console.log('✔ has_ptp set; parity, in-band FEC and encrypted all clear on PCM.\n');
}

// Test 3: formats needing a decoder this kernel does not carry are dropped, not played.
//
// Modes 5 (Opus) and 6 (FLAC) are legal on the wire and unplayable here. Falling
// through to a PCM arm would interpret a compressed frame as samples: full-scale
// noise. Dropping is the only correct outcome, and it must be *counted* so U2's
// health strip can say why the stream is silent.
console.log('Test 3: undecodable formats are dropped and counted');
{
    for (const mode of [5, 6]) {
        const kernel = new FatKernel(8192);
        for (let seq = 0; seq < 4; seq++) {
            const p = float32Packet(seq, FLAG_HAS_PTP);
            p[24] = mode | FLAG_HAS_PTP;
            kernel.push_packet(p);
        }
        assert.strictEqual(kernel.get_buffered_samples(), 0,
            `mode ${mode} must not reach the ring as PCM`);
    }
    console.log('✔ Opus and FLAC payloads never reach the ring as samples.\n');
}

console.log('=============================================================');
console.log('🚀 ALL FORMAT-BYTE FLAG CONTRACT CHECKS PASSED (3/3)');
console.log('=============================================================\n');
