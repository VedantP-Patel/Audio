/**
 * One wire format, end to end, through the bundles that actually ship.
 *
 * The browser sender is `wasm-pcm-extractor` (public/wasm-pcm-extractor/) and the
 * browser receiver is `FatKernel` inside dsp-kernel (public/dsp-kernel.wasm).
 * They are separate WebAssembly modules with separate linear memories, compiled
 * from separate crates, and until now nothing checked that one could read the
 * other: the extractor carried its own hand-written transcription of the RTP
 * header (which still wrote the pre-fix `seq >> 32` in bytes 28..32) and emitted
 * no AEAD tag at all, while the receiver rejected every packet that lacked one.
 *
 * This test pins the layout with a golden header vector and then drives real
 * packets from the sender into the receiver, keyed and unkeyed.
 *
 * ESM (.mjs) because both wasm-bindgen glue files are ES modules.
 */

import assert from 'node:assert';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { initSync as initExtractor, ExtractorKernel } from '../public/wasm-pcm-extractor/wasm-pcm-extractor.js';
import { initSync as initDsp, FatKernel } from '../public/dsp-kernel.mjs';

const __dirname = dirname(fileURLToPath(import.meta.url));

console.log('── Running Unified Wire Format Interop Verification ──\n');

const extractorWasm = initExtractor({
    module: readFileSync(join(__dirname, '../public/wasm-pcm-extractor/wasm-pcm-extractor_bg.wasm')),
});
initDsp({ module: readFileSync(join(__dirname, '../public/dsp-kernel.wasm')) });

const RTP_HEADER_SIZE = 32;
const AEAD_TAG_SIZE = 16;
const SAMPLE_RATE = 48000;
const SSRC = 0xdeadbeef;
const FRAMES = 64;
const INT16_PAYLOAD = FRAMES * 4;
const KEY_A = '0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0';
const KEY_B = 'ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100';

/** A sender, optionally keyed, plus the helpers to drive one block through it. */
function makeSender(keyHex) {
    const kernel = new ExtractorKernel(4096, SAMPLE_RATE, 0 /* int16 */, SSRC);
    if (keyHex) {
        assert.ok(kernel.set_crypto_key(keyHex), 'set_crypto_key must accept a 64-hex-char key');
        assert.ok(kernel.is_encrypted(), 'is_encrypted must report the installed key');
    }
    const ptrL = kernel.get_ring_l_ptr();
    const ptrR = kernel.get_ring_r_ptr();

    return (timeUs) => {
        // Views are rebuilt every call: `process_block` can grow the output buffer,
        // and a memory growth detaches every existing ArrayBuffer view.
        const l = new Float32Array(extractorWasm.memory.buffer, ptrL, FRAMES);
        const r = new Float32Array(extractorWasm.memory.buffer, ptrR, FRAMES);
        for (let i = 0; i < FRAMES; i++) {
            // A quarter-scale sine, well clear of the limiter and of the dither floor.
            l[i] = 0.25 * Math.sin((2 * Math.PI * i) / FRAMES);
            r[i] = -l[i];
        }
        const len = kernel.process_block(FRAMES, false, timeUs);
        const out = new Uint8Array(extractorWasm.memory.buffer, kernel.get_output_ptr(), len);
        return out.slice();
    };
}

// Test 1: golden header bytes.
//
// Every field of the 32-byte header, for seq 0, spelled out. If any sender's idea
// of the layout drifts, this is the test that fails first.
console.log('Test 1: the 32-byte header matches a golden vector');
{
    const send = makeSender(null);
    const TIME_US = 0x0000000102030405; // exactly representable as an f64
    const packet = send(TIME_US);

    assert.strictEqual(packet.length, RTP_HEADER_SIZE + INT16_PAYLOAD,
        'an unkeyed int16 packet is header + 4 bytes per stereo frame, with no tag');

    const expected = Uint8Array.from([
        0x90, 0x60,             // V=2 P=0 X=1 CC=0 | M=0 PT=96
        0x00, 0x00,             // low 16 bits of seq (0)
        0x02, 0x03, 0x04, 0x05, // RTP timestamp: low 32 bits of time_us, big endian
        0xde, 0xad, 0xbe, 0xef, // SSRC, big endian
        0x12, 0x34,             // extension profile
        0x00, 0x04,             // extension length, 4 words
        0x05, 0x04, 0x03, 0x02, 0x01, 0x00, 0x00, 0x00, // time_us, little endian
        0x20,                   // flags: int16 (0) | has_ptp (0x20)
        0x80, 0xbb, 0x00,       // 48000, 24-bit little endian
        0x00, 0x00, 0x00, 0x00, // seq >> 16, big endian
    ]);
    assert.deepStrictEqual(Buffer.from(packet.slice(0, RTP_HEADER_SIZE)), Buffer.from(expected),
        'header layout must match the golden vector');
    console.log('✔ Header layout pinned (32 bytes, seq 0, SSRC 0xdeadbeef, 48 kHz).\n');
}

// Test 2: bits 16..32 of the sequence number reach the wire.
//
// Bytes 28..32 carry `seq >> 16`. The extractor wrote `seq >> 32` here long after
// the native senders were corrected, which dropped 16 bits of the counter and put
// browser packets in a different sequence space from everyone else's.
console.log('Test 2: the sequence number survives past 16 bits');
{
    const send = makeSender(null);
    let last = null;
    for (let i = 0; i <= 70000; i++) last = send(1000 + i);

    const seqLow = (last[2] << 8) | last[3];
    const seqHigh = (last[28] << 24) | (last[29] << 16) | (last[30] << 8) | last[31];
    const seq = seqHigh * 0x10000 + seqLow;
    assert.strictEqual(seq, 70000, 'the header must reconstruct the full 48-bit counter');
    assert.ok(seqHigh > 0, 'past 65535 the high field must be non-zero');
    console.log(`✔ Sequence 70000 round-trips through the header (high=${seqHigh}, low=${seqLow}).\n`);
}

// Test 3: a keyed sender's packets authenticate in the keyed receiver.
console.log('Test 3: sealed packets are accepted by FatKernel with the same key');
{
    const send = makeSender(KEY_A);
    const rx = new FatKernel(8192);
    assert.ok(rx.set_crypto_key(KEY_A), 'FatKernel must accept the same key');

    for (let i = 0; i < 8; i++) {
        const packet = send(1_000_000 + i * 1333);
        assert.strictEqual(packet.length, RTP_HEADER_SIZE + INT16_PAYLOAD + AEAD_TAG_SIZE,
            'a sealed packet carries exactly one Poly1305 tag of overhead');
        rx.push_packet(packet);
    }

    assert.strictEqual(rx.get_dropped_packets(), 0, 'no sealed packet may be dropped');
    assert.ok(rx.get_buffered_samples() > 0, 'decrypted audio must reach the ring buffer');
    console.log(`✔ 8 sealed packets accepted, ${rx.get_buffered_samples()} samples buffered.\n`);
}

// Test 4: the wrong key, a tampered byte, a truncated datagram, and an unsealed
// packet are all rejected rather than played as noise.
console.log('Test 4: unauthentic packets are dropped');
{
    const send = makeSender(KEY_A);
    const packets = [];
    for (let i = 0; i < 4; i++) packets.push(send(2_000_000 + i * 1333));

    const wrongKey = new FatKernel(8192);
    assert.ok(wrongKey.set_crypto_key(KEY_B));
    for (const p of packets) wrongKey.push_packet(p);
    assert.strictEqual(wrongKey.get_dropped_packets(), packets.length,
        'every packet must fail authentication under a different room key');

    const tampered = new FatKernel(8192);
    assert.ok(tampered.set_crypto_key(KEY_A));
    for (const p of packets) {
        const bad = p.slice();
        bad[RTP_HEADER_SIZE + 5] ^= 0x01; // flip one bit of ciphertext
        tampered.push_packet(bad);
    }
    assert.strictEqual(tampered.get_dropped_packets(), packets.length,
        'a single flipped ciphertext bit must fail the tag');

    const truncated = new FatKernel(8192);
    assert.ok(truncated.set_crypto_key(KEY_A));
    // Shorter than header + tag: there is no such thing as a valid short packet
    // once a key is installed (this used to fall through as cleartext audio).
    truncated.push_packet(packets[0].slice(0, RTP_HEADER_SIZE + 8));
    assert.strictEqual(truncated.get_dropped_packets(), 1, 'a runt datagram must be dropped');

    const unsealed = new FatKernel(8192);
    assert.ok(unsealed.set_crypto_key(KEY_A));
    const clear = makeSender(null);
    for (let i = 0; i < 4; i++) unsealed.push_packet(clear(3_000_000 + i * 1333));
    assert.strictEqual(unsealed.get_dropped_packets(), 4,
        'a cleartext packet must not be accepted into an encrypted room');

    console.log('✔ Wrong key, bit flip, truncation, and missing tag all rejected.\n');
}

// Test 5: the retired FEC redundancy knob cannot change the wire.
//
// S0-2 deleted XOR parity from every sender, and `set_fec_redundancy` became a no-op
// that must not be able to change the wire. This test used to assert the *old* format —
// payload copies growing to three as the parity slots filled — and had not been run
// since, so it was asserting a contract the code had deliberately abandoned. The
// invariant worth pinning is the current one, and it is pinned from both sides: this
// test drives the shipped bundles, `every_packet_carries_exactly_one_sealed_payload` in
// `wasm-pcm-extractor` drives the crate.
console.log('Test 5: redundancy is a no-op and cannot change the wire');
{
    const kernel = new ExtractorKernel(4096, SAMPLE_RATE, 0, SSRC);
    assert.ok(kernel.set_crypto_key(KEY_A));
    kernel.set_fec_redundancy(2);
    const ptrL = kernel.get_ring_l_ptr();
    const ptrR = kernel.get_ring_r_ptr();

    const rx = new FatKernel(8192);
    assert.ok(rx.set_crypto_key(KEY_A));

    // Five packets, which is past the point where the old code began appending parity
    // copies: every one of them is a single sealed payload.
    for (let n = 0; n < 5; n++) {
        const l = new Float32Array(extractorWasm.memory.buffer, ptrL, FRAMES);
        const r = new Float32Array(extractorWasm.memory.buffer, ptrR, FRAMES);
        for (let i = 0; i < FRAMES; i++) {
            l[i] = 0.2 * Math.sin((2 * Math.PI * (i + n * FRAMES)) / 128);
            r[i] = -l[i];
        }
        const len = kernel.process_block(FRAMES, false, 4_000_000 + n * 1333);
        assert.strictEqual(len, RTP_HEADER_SIZE + INT16_PAYLOAD + AEAD_TAG_SIZE,
            `packet ${n} must be one payload plus one tag, whatever redundancy was asked for`);
        const packet = new Uint8Array(extractorWasm.memory.buffer, kernel.get_output_ptr(), len).slice();
        // The freed parity flag must be clear: a receiver that still honours it would
        // split this payload in three.
        assert.strictEqual(packet[24] & 0x40, 0, `packet ${n} still flags a parity copy`);
        rx.push_packet(packet);
    }

    assert.strictEqual(rx.get_dropped_packets(), 0,
        'the receiver authenticates the whole sealed region');
    console.log('✔ Redundancy-2 is inert; every packet is one sealed payload.\n');
}

// Test 6: a keyless receiver drops sealed packets instead of playing ciphertext.
//
// `decrypt_packet_if_needed` used to return the datagram untouched whenever no key
// was installed, so a listener who never entered the room key had 16 bytes of
// Poly1305 tag and a payload of ciphertext handed straight to the PCM decoder.
// Uniform random bytes are full-scale samples in every layout: digital white noise
// at listening volume, into headphones. The length gives nothing away either — a
// sealed int16 payload is `frames * 4 + 16`, still a whole number of frames — so
// senders now stamp 0x10 into the format byte, inside the authenticated header.
console.log('Test 6: a receiver with no key drops sealed packets');
{
    const send = makeSender(KEY_A);
    const clear = makeSender(null);

    const sealed = send(5_000_000);
    assert.strictEqual(sealed[24] & 0x10, 0x10, 'a sealed packet must advertise the flag');
    assert.strictEqual(sealed[24] & 0x0f, 0x00, 'and must leave the int16 format tag alone');
    assert.strictEqual(clear(5_000_000)[24] & 0x10, 0,
        'an unsealed packet must not claim to be sealed');

    const keyless = new FatKernel(8192);
    for (let i = 0; i < 4; i++) keyless.push_packet(send(5_100_000 + i * 1333));
    assert.strictEqual(keyless.get_dropped_packets(), 4,
        'ciphertext must be dropped by a receiver that cannot decrypt it');
    assert.strictEqual(keyless.get_buffered_samples(), 0,
        'and no part of it may reach the ring buffer');

    // The same receiver still plays an unencrypted stream.
    for (let i = 0; i < 8; i++) keyless.push_packet(clear(5_200_000 + i * 1333));
    assert.strictEqual(keyless.get_dropped_packets(), 4, 'cleartext must not be dropped');
    assert.ok(keyless.get_buffered_samples() > 0, 'cleartext must still play');
    console.log('✔ Sealed packets dropped without a key; cleartext unaffected.\n');
}

// Test 7: two senders sharing a room key do not share a keystream.
//
// CRYPTO-01, checked against the shipped bundle rather than only in Rust. The
// nonce used to be `seq(8) || key[0..16]`, which depends on nothing but the key
// and the counter — so two people broadcasting into the same room, or one person
// restarting a broadcast, both began at seq 0 and encrypted different audio under
// identical (key, nonce) pairs. XChaCha20 is a stream cipher, so XORing the two
// ciphertexts cancels the key and leaves the XOR of the two plaintexts; Poly1305
// also stops being a one-time MAC, which is a forgery. The nonce now carries the
// per-session SSRC from the header (bytes 8..12), which is authenticated.
console.log('Test 7: two SSRCs on one room key produce different keystreams');
{
    /** Same key, same input, same sequence number — only the SSRC differs. */
    const capture = (ssrc) => {
        const kernel = new ExtractorKernel(4096, SAMPLE_RATE, 0, ssrc);
        assert.ok(kernel.set_crypto_key(KEY_A));
        const l = new Float32Array(extractorWasm.memory.buffer, kernel.get_ring_l_ptr(), FRAMES);
        const r = new Float32Array(extractorWasm.memory.buffer, kernel.get_ring_r_ptr(), FRAMES);
        for (let i = 0; i < FRAMES; i++) {
            l[i] = 0.25 * Math.sin((2 * Math.PI * i) / FRAMES);
            r[i] = -l[i];
        }
        const len = kernel.process_block(FRAMES, false, 6_000_000);
        return new Uint8Array(extractorWasm.memory.buffer, kernel.get_output_ptr(), len).slice();
    };

    const a = capture(0x11111111);
    const b = capture(0x22222222);
    const ctA = Buffer.from(a.subarray(RTP_HEADER_SIZE, a.length - AEAD_TAG_SIZE));
    const ctB = Buffer.from(b.subarray(RTP_HEADER_SIZE, b.length - AEAD_TAG_SIZE));
    assert.strictEqual(ctA.length, INT16_PAYLOAD);
    assert.notDeepStrictEqual(ctA, ctB,
        'identical audio at seq 0 must not encrypt identically under one room key');

    // Both still decode, and each only under its own header.
    const rx = new FatKernel(8192);
    assert.ok(rx.set_crypto_key(KEY_A));
    rx.push_packet(a);
    assert.strictEqual(rx.get_dropped_packets(), 0, 'the sender-side nonce must match the receiver');

    // Rewriting the SSRC is a forgery: it is associated data, so the tag covers it.
    const forged = a.slice();
    forged[8] ^= 0xff;
    const rx2 = new FatKernel(8192);
    assert.ok(rx2.set_crypto_key(KEY_A));
    rx2.push_packet(forged);
    assert.strictEqual(rx2.get_dropped_packets(), 1, 'an SSRC rewrite must fail the tag');
    console.log('✔ Per-SSRC nonces: same key and sequence, different keystream.\n');
}

console.log('=============================================================');
console.log('🚀 ALL UNIFIED WIRE FORMAT INTEROP CHECKS PASSED (7/7)');
console.log('=============================================================\n');
