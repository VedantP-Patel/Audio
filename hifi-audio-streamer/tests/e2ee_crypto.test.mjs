/**
 * Per-Room E2EE verification, on the path that actually ships.
 *
 * This file used to exercise `AudioCrypto`, a second and incompatible framing
 * (`counter_le64 || ChaCha20-Poly1305(whole packet)`) that no sender or receiver
 * in this repository has used since BLOCK-03. Testing it proved nothing about
 * the audio path and kept a dead export alive. The real path is:
 *
 *     ExtractorKernel (browser sender, wasm-pcm-extractor)
 *         -> 32-byte header + XChaCha20-Poly1305-sealed payload
 *             -> FatKernel (browser receiver, dsp-kernel)
 *
 * Both types live in the same bundle — dsp-kernel is a dependency of
 * wasm-pcm-extractor — so one instance drives the whole loop through one
 * linear memory.
 *
 * Wrong-key, tamper and truncation rejection are covered against the Rust
 * reference in tests/wire_format_interop.test.mjs; what is unique here is that
 * the two *browser* halves agree, that replays are rejected, and that a bad key
 * is reported rather than silently ignored.
 */

import assert from 'node:assert';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { initSync, ExtractorKernel, FatKernel } from '../public/wasm-pcm-extractor/wasm-pcm-extractor.js';

const __dirname = dirname(fileURLToPath(import.meta.url));

console.log('── Running Per-Room E2EE (XChaCha20-Poly1305) Verification ──\n');

const wasm = initSync({
    module: readFileSync(join(__dirname, '../public/wasm-pcm-extractor/wasm-pcm-extractor_bg.wasm')),
});

const RTP_HEADER_SIZE = 32;
const AEAD_TAG_SIZE = 16;
const SAMPLE_RATE = 48000;
const SSRC = 0x1234abcd;
const FRAMES = 128;
const CAPACITY = 65536;

const MODE_INT16 = 0;
const MODE_FLOAT32 = 1;
const MODE_INT24 = 4;

const KEY = Array.from({ length: 32 }, (_, i) => ((i * 7 + 13) & 0xff).toString(16).padStart(2, '0')).join('');
const KEY2 = Array.from({ length: 32 }, (_, i) => ((i * 11 + 5) & 0xff).toString(16).padStart(2, '0')).join('');

/** One block of a smooth 375 Hz sine (one whole period per block), well below clip. */
function sine(i) {
    const t = (2 * Math.PI * i) / FRAMES;
    return [0.5 * Math.sin(t), 0.5 * Math.sin(t + Math.PI / 3)];
}

// The sender runs a 10 Hz one-pole DC blocker, so what comes back is the input
// through that filter, not the input. Its steady-state response is analytic —
// H(z) = (1 - z^-1) / (1 - a z^-1) on the unit circle — which lets the round-trip
// be compared to a few parts in 10^4 instead of behind a tolerance loose enough
// to hide a real decode bug. Same derivation as tests/noise_shaping.test.js.
const DC_A = Math.fround(1 - (10 * 2 * Math.PI) / SAMPLE_RATE);
const W = (2 * Math.PI) / FRAMES;
const SETTLE_BLOCKS = 40; // ~13 time constants of the 10 Hz filter at 128 frames

const DC = (() => {
    const cw = Math.cos(W), sw = Math.sin(W);
    const nRe = 1 - cw, nIm = sw;
    const dRe = 1 - DC_A * cw, dIm = DC_A * sw;
    const den = dRe * dRe + dIm * dIm;
    const re = (nRe * dRe + nIm * dIm) / den;
    const im = (nIm * dRe - nRe * dIm) / den;
    return { mag: Math.hypot(re, im), phase: Math.atan2(im, re) };
})();

/** What the receiver should see once the sender's DC blocker has settled. */
function expected(i) {
    return [
        0.5 * DC.mag * Math.sin(W * i + DC.phase),
        0.5 * DC.mag * Math.sin(W * i + Math.PI / 3 + DC.phase),
    ];
}

/**
 * Capture one block and return the packet bytes as a detached copy.
 * The views are rebuilt every call: `process_block` can grow linear memory,
 * which detaches any previously created typed array.
 */
function capture(kernel, fill = sine) {
    const l = new Float32Array(wasm.memory.buffer, kernel.get_ring_l_ptr(), FRAMES);
    const r = new Float32Array(wasm.memory.buffer, kernel.get_ring_r_ptr(), FRAMES);
    for (let i = 0; i < FRAMES; i++) {
        const [lv, rv] = fill(i);
        l[i] = lv;
        r[i] = rv;
    }
    const len = kernel.process_block(FRAMES, false, 0);
    assert.ok(len > RTP_HEADER_SIZE, `process_block must emit a packet (got ${len} bytes)`);
    return new Uint8Array(wasm.memory.buffer, kernel.get_output_ptr(), len).slice();
}

/** Drain `FRAMES` frames of playback at unity rate and return [left, right]. */
function playback(kernel) {
    // buffered == target and ratio 1.0 keeps the PLL's drift term at exactly zero,
    // so this is a straight read rather than a resample.
    const buffered = kernel.get_buffered_samples();
    kernel.read_audio_block(FRAMES, buffered, buffered, 1.0, false);
    return [
        new Float32Array(wasm.memory.buffer, kernel.get_output_l_ptr(), FRAMES).slice(),
        new Float32Array(wasm.memory.buffer, kernel.get_output_r_ptr(), FRAMES).slice(),
    ];
}

// Test 1: the two browser halves agree — sealed capture decodes back to audio.
console.log('Test 1: ExtractorKernel -> FatKernel round-trips sealed audio');
{
    const tx = new ExtractorKernel(CAPACITY, SAMPLE_RATE, MODE_INT24, SSRC);
    const rx = new FatKernel(CAPACITY);
    assert.strictEqual(tx.set_crypto_key(KEY), true, 'sender must accept a 64-hex-char key');
    assert.strictEqual(rx.set_crypto_key(KEY), true, 'receiver must accept the same key');
    assert.strictEqual(tx.is_encrypted(), true, 'sender must report that it is sealing');

    const packet = capture(tx);
    assert.strictEqual(packet.length, RTP_HEADER_SIZE + FRAMES * 6 + AEAD_TAG_SIZE,
        'int24 packet = header + 6 bytes/frame + one AEAD tag');

    // Settle the sender's DC blocker before the block that gets measured, so the
    // comparison below is against steady state rather than a step response. These
    // blocks are discarded, which also leaves the receiver's ring holding exactly
    // one block at read index 0.
    for (let i = 0; i < SETTLE_BLOCKS; i++) capture(tx);
    const settled = capture(tx);

    rx.push_packet(settled);
    assert.strictEqual(rx.get_dropped_packets(), 0, 'a correctly sealed packet must authenticate');
    assert.strictEqual(rx.get_replayed_packets(), 0, 'the first packet is not a replay');
    assert.strictEqual(rx.get_buffered_samples(), FRAMES,
        `one int24 packet must decode to ${FRAMES} frames, not 1.5x that as int16`);

    const [outL, outR] = playback(rx);
    let worst = 0;
    for (let i = 0; i < FRAMES; i++) {
        const [refL, refR] = expected(i);
        worst = Math.max(worst, Math.abs(outL[i] - refL), Math.abs(outR[i] - refR));
    }
    // int24 quantisation is ~1.2e-7 FS; anything near 1e-3 means the payload was
    // misread, and a failed decrypt played as audio would be near full scale.
    assert.ok(worst < 1e-3, `decoded audio must track the input (worst error ${worst.toExponential(2)})`);
    console.log(`✔ ${packet.length}B sealed int24 packet decoded; worst sample error ${worst.toExponential(2)}.\n`);
}

// Test 2: the relay only ever sees ciphertext.
console.log('Test 2: the payload on the wire is not the plaintext');
{
    const sealed = new ExtractorKernel(CAPACITY, SAMPLE_RATE, MODE_INT16, SSRC);
    const clear = new ExtractorKernel(CAPACITY, SAMPLE_RATE, MODE_INT16, SSRC);
    sealed.set_crypto_key(KEY);
    assert.strictEqual(clear.is_encrypted(), false, 'a kernel with no key must not claim encryption');

    const a = capture(sealed);
    const b = capture(clear);
    // Same input, same sequence number, same mode: only the sealing differs.
    assert.strictEqual(b.length, RTP_HEADER_SIZE + FRAMES * 4, 'cleartext packet carries no tag');
    assert.strictEqual(a.length, b.length + AEAD_TAG_SIZE, 'sealing adds exactly one tag');

    const plainPayload = Buffer.from(b.subarray(RTP_HEADER_SIZE));
    const wirePayload = Buffer.from(a.subarray(RTP_HEADER_SIZE));
    assert.ok(!wirePayload.includes(plainPayload), 'the plaintext payload must not appear on the wire');

    // The header stays in the clear on purpose — it is the AEAD's associated data.
    // One bit of it does differ: 0x10 in the format byte marks the packet as
    // sealed, so a receiver holding no key can drop ciphertext instead of decoding
    // it as samples (which is full-scale noise). It is stamped before the AEAD
    // call, so it is authenticated along with the rest of the header.
    assert.strictEqual(a[24] & 0x10, 0x10, 'a sealed packet advertises the flag');
    assert.strictEqual(b[24] & 0x10, 0, 'a cleartext packet does not');
    assert.strictEqual(a[24] & 0x0f, b[24] & 0x0f, 'and the format tag is untouched');

    const sealedHeader = Buffer.from(a.subarray(0, RTP_HEADER_SIZE));
    sealedHeader[24] &= ~0x10;
    assert.deepStrictEqual(
        sealedHeader,
        Buffer.from(b.subarray(0, RTP_HEADER_SIZE)),
        'apart from that one flag the 32-byte header is authenticated, not encrypted',
    );
    console.log(`✔ Payload sealed (${plainPayload.length}B plaintext absent from the wire).\n`);
}

// Test 3: a replayed packet is rejected, and rejected *without* disturbing playback.
//
// This is the assertion the old AudioCrypto test was standing in for, and until
// this session the shipped receiver had no replay window at all. It matters more
// than de-duplication: `JitterBuffer::insert` resynchronises (flushes) whenever a
// sequence lands more than 256 from what it expects, so one captured datagram
// re-sent at the right moment cost an audible dropout — repeatable forever, with
// no key, and authentic to the AEAD by construction.
console.log('Test 3: replayed packets are rejected by the receiver');
{
    const tx = new ExtractorKernel(CAPACITY, SAMPLE_RATE, MODE_INT16, SSRC);
    const rx = new FatKernel(CAPACITY);
    tx.set_crypto_key(KEY);
    rx.set_crypto_key(KEY);

    const first = capture(tx);
    const second = capture(tx);

    rx.push_packet(first);
    rx.push_packet(second);
    const buffered = rx.get_buffered_samples();
    assert.strictEqual(rx.get_replayed_packets(), 0, 'two fresh packets are not replays');

    rx.push_packet(first);
    rx.push_packet(second);
    rx.push_packet(first);
    assert.strictEqual(rx.get_replayed_packets(), 3, 'every re-sent packet must be counted as a replay');
    assert.strictEqual(rx.get_buffered_samples(), buffered,
        'a replay must not add samples to the playback ring');
    assert.strictEqual(rx.get_dropped_packets(), 0,
        'a replay authenticated fine — it is not a decode failure');

    // A far-future forgery must not poison the window against genuine packets:
    // the sequence number is only trusted after the tag verifies, so a packet
    // that fails authentication never reaches the replay filter at all.
    const forged = second.slice();
    forged[28] = 0x7f; // claim a sequence ~2^31 ahead
    rx.push_packet(forged);
    assert.strictEqual(rx.get_dropped_packets(), 1, 'the forged header must fail authentication');
    const third = capture(tx);
    rx.push_packet(third);
    assert.strictEqual(rx.get_replayed_packets(), 3,
        'a rejected forgery must not make the next genuine packet look replayed');
    assert.ok(rx.get_buffered_samples() > buffered, 'the genuine packet after it must still play');
    console.log('✔ 3 replays rejected; a forged far-future sequence did not poison the window.\n');
}

// Test 4: a re-key forgets the window, or the new sender's stream is rejected whole.
console.log('Test 4: re-keying resets the replay window');
{
    const tx = new ExtractorKernel(CAPACITY, SAMPLE_RATE, MODE_INT16, SSRC);
    const rx = new FatKernel(CAPACITY);
    tx.set_crypto_key(KEY);
    rx.set_crypto_key(KEY);
    for (let i = 0; i < 4; i++) rx.push_packet(capture(tx));
    assert.strictEqual(rx.get_replayed_packets(), 0, 'sequential packets are all fresh');

    // A new room key means a new sender, counting from zero again.
    const tx2 = new ExtractorKernel(CAPACITY, SAMPLE_RATE, MODE_INT16, SSRC);
    tx2.set_crypto_key(KEY2);
    rx.set_crypto_key(KEY2);
    const before = rx.get_buffered_samples();
    rx.push_packet(capture(tx2)); // sequence 0 again
    assert.strictEqual(rx.get_replayed_packets(), 0,
        'the new sender restarting at sequence 0 must not be mistaken for a replay');
    assert.ok(rx.get_buffered_samples() > before, 'the re-keyed stream must play');
    console.log('✔ Re-key forgot the old high-water mark and accepted sequence 0.\n');
}

// Test 5: a bad key is reported, not silently ignored.
console.log('Test 5: malformed keys are rejected by both halves');
{
    const tx = new ExtractorKernel(CAPACITY, SAMPLE_RATE, MODE_INT16, SSRC);
    const rx = new FatKernel(CAPACITY);
    for (const [what, key] of [
        ['too short', KEY.slice(0, 62)],
        ['too long', KEY + '00'],
        ['not hex', 'z'.repeat(64)],
        ['empty', ''],
    ]) {
        assert.strictEqual(tx.set_crypto_key(key), false, `sender must reject a ${what} key`);
        assert.strictEqual(rx.set_crypto_key(key), false, `receiver must reject a ${what} key`);
    }
    assert.strictEqual(tx.is_encrypted(), false, 'a rejected key must leave the sender in the clear');
    console.log('✔ Short, long, non-hex and empty keys all rejected.\n');
}

// Test 6: sealing works in every wire mode, and clearing the key really clears it.
console.log('Test 6: all wire modes seal, and clear_crypto_key restores cleartext');
{
    for (const [name, mode, bytesPerFrame] of [
        ['int16', MODE_INT16, 4],
        ['int24', MODE_INT24, 6],
        ['float32', MODE_FLOAT32, 8],
    ]) {
        const tx = new ExtractorKernel(CAPACITY, SAMPLE_RATE, mode, SSRC);
        const rx = new FatKernel(CAPACITY);
        tx.set_crypto_key(KEY);
        rx.set_crypto_key(KEY);
        const packet = capture(tx);
        assert.strictEqual(packet.length, RTP_HEADER_SIZE + FRAMES * bytesPerFrame + AEAD_TAG_SIZE,
            `${name} sealed packet length`);
        rx.push_packet(packet);
        assert.strictEqual(rx.get_dropped_packets(), 0, `${name} must authenticate`);
        assert.ok(rx.get_buffered_samples() >= FRAMES, `${name} must decode to audio`);

        // Now drop the key on both ends: the same audio must still flow, unsealed.
        tx.clear_crypto_key();
        rx.clear_crypto_key();
        assert.strictEqual(tx.is_encrypted(), false, `${name}: key cleared`);
        const clearPacket = capture(tx);
        assert.strictEqual(clearPacket.length, RTP_HEADER_SIZE + FRAMES * bytesPerFrame,
            `${name} cleartext packet carries no tag`);
        const before = rx.get_buffered_samples();
        rx.push_packet(clearPacket);
        assert.strictEqual(rx.get_dropped_packets(), 0, `${name} cleartext must parse`);
        assert.ok(rx.get_buffered_samples() > before, `${name} cleartext must decode to audio`);
    }
    console.log('✔ int16, int24 and float32 all seal, authenticate and fall back to cleartext.\n');
}

console.log('=============================================================');
console.log('🚀 ALL PER-ROOM E2EE (XChaCha20-Poly1305) CHECKS PASSED (6/6)');
console.log('=============================================================\n');
