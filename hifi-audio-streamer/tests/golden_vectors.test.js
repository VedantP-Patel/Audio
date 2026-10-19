/**
 * Golden wire vectors, browser side: the shipped WebAssembly kernel decoding the
 * same hand-authored bytes as `hifi-core/tests/golden_vectors.rs`.
 *
 * R1. The 32-byte header used to be restated in four places, and one of the
 * restatements — `src/audio/PacketCodec.ts` — read every flag out of byte 0, which
 * on the real wire is the constant RTP `V/P/X/CC` byte `0x90`. Its `hasFec1` was
 * therefore always true, its payload length always halved, and its format tag
 * always `0x90 & 0x1F = 0x10`, a format that does not exist. It never decoded a
 * real packet in its life and no test ever handed it one. That file is now deleted,
 * `hifi-core::packet` is the only header implementation, and this suite is half of
 * the fence that keeps a fifth restatement from appearing: the fixture is bytes, so
 * an implementation cannot pass by agreeing with its sibling.
 *
 * What is asserted here that the Rust side cannot assert:
 *
 *   - The **framing** consequence of picking the wrong decode arm, measured as the
 *     ring's own frame count. This is the whole defect class: a mis-selected arm
 *     reads a 6-byte int24 frame as 4-byte int16 and buffers 1.5x the frames, so
 *     the audio plays 1.5x fast at full-scale noise while every loss and drop
 *     counter reads zero.
 *   - That the kernel refuses Opus and FLAC rather than treating a compressed frame
 *     as samples, since this build carries no decoder for either.
 *
 * `read_audio_block` is called with `ratio = 1.0` and `smoothed == target ==
 * available`, which puts the drift error at zero, inside the deadband, and the
 * resampler's read step at exactly 1.0 — so the render is a passthrough and the
 * decoded values are directly comparable. Any future change that makes unity
 * non-transparent will fail here, which is the same property
 * `hifi-core/tests/bit_exactness.rs` defends natively.
 */

import assert from 'node:assert';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { initSync, FatKernel } from '../public/dsp-kernel.mjs';

const __dirname = dirname(fileURLToPath(import.meta.url));
const wasm = initSync({ module: readFileSync(join(__dirname, '../public/dsp-kernel.wasm')) });
const fixture = JSON.parse(readFileSync(join(__dirname, 'fixtures/wire_vectors.json'), 'utf8'));

console.log('── Running Golden Wire-Vector Verification (WebAssembly kernel) ──\n');

const RING = 8192;
const byName = (name) => {
    const v = fixture.vectors.find((x) => x.name === name);
    assert.ok(v, `the fixture must keep the ${name} vector`);
    return v;
};
const raw = (v) => Uint8Array.from(Buffer.from(v.hex, 'hex'));

/**
 * Push one packet and render exactly the frames it should have produced.
 * Returns `null` when nothing reached the ring, which is the correct outcome for
 * every reject and for the two compressed formats.
 */
function decodeOne(v) {
    const kernel = new FatKernel(RING);
    kernel.push_packet(raw(v));
    const frames = kernel.get_buffered_samples();
    if (frames < 1) {
        return { frames, dropped: kernel.get_dropped_packets(), samples: null };
    }
    kernel.read_audio_block(frames, frames, frames, 1.0, false);
    const l = new Float32Array(wasm.memory.buffer, kernel.get_output_l_ptr(), frames).slice();
    const r = new Float32Array(wasm.memory.buffer, kernel.get_output_r_ptr(), frames).slice();
    return {
        frames,
        dropped: kernel.get_dropped_packets(),
        samples: Array.from({ length: frames }, (_, i) => [l[i], r[i]]),
    };
}

// Test 1: the header's fixed size, and the frame count every format implies.
//
// `payload_len` is `total - 32` for every vector in the fixture, with no flag
// shortening it. The count that follows is `payload_len / stride`, and getting the
// stride wrong is the silent failure: no counter moves.
console.log('Test 1: fixed 32-byte header, and the frame count each format implies');
{
    assert.strictEqual(fixture.header_size, 32, 'the fixture states the wire header size');
    let pcmVectors = 0;
    for (const v of fixture.vectors) {
        const bytes = raw(v);
        const e = v.expect;
        assert.strictEqual(bytes.length - 32, e.payload_len,
            `${v.name}: the payload is everything after the fixed header`);

        if (e.frame_count === null) continue;
        pcmVectors++;
        const got = decodeOne(v);
        assert.strictEqual(got.frames, e.frame_count,
            `${v.name}: expected ${e.frame_count} frames in the ring, got ${got.frames} — ` +
            `a mismatch here means the decode arm sized the frame wrongly`);
        assert.strictEqual(got.dropped, 0, `${v.name}: a well-formed packet must not be dropped`);
    }
    assert.ok(pcmVectors >= 8, `every PCM format must be covered (only ${pcmVectors} vectors)`);
    console.log(`✔ ${pcmVectors} PCM vectors framed correctly from a fixed 32-byte header.\n`);
}

// Test 2: sample values, against the spec rather than against the Rust decoder.
//
// The tolerance is per-vector and lives in the fixture: zero for float32 and
// float64, which are not scaled at all, and 2^-23 for the integer formats, because
// this kernel carries its scale reciprocals in `f32` while `hifi_core` decodes in
// `f64`. Int32 full-scale positive is exactly 1.0 here and 0.9999999995343387
// there, and that difference is inaudible and structural. It is also four orders of
// magnitude tighter than any wrong-arm decode.
console.log('Test 2: decoded samples match the authored values');
{
    let checked = 0;
    for (const v of fixture.vectors) {
        if (!v.expect.samples) continue;
        const { samples } = decodeOne(v);
        const tol = v.expect.tolerance;
        v.expect.samples.forEach(([wl, wr], i) => {
            const [gl, gr] = samples[i];
            assert.ok(Math.abs(gl - wl) <= tol,
                `${v.name} frame ${i} left: expected ${wl}, got ${gl} (tolerance ${tol})`);
            assert.ok(Math.abs(gr - wr) <= tol,
                `${v.name} frame ${i} right: expected ${wr}, got ${gr} (tolerance ${tol})`);
            checked++;
        });
    }
    console.log(`✔ ${checked} stereo frames across every PCM format.\n`);
}

// Test 3: the high nibble is flags and nothing but flags.
//
// `tests/format_flags.test.js` pins this over six synthesised combinations; this
// pins it against the checked-in bytes, so the two cannot drift apart from a shared
// generator. `int16-every-high-nibble-flag-set` sets encrypted-adjacent 0x80, the
// retired 0x40 and has_ptp 0x20 all at once.
console.log('Test 3: no high-nibble flag reaches the decode arm');
{
    const reference = decodeOne(byName('int16-4-frames'));
    assert.ok(reference.samples.some(([l]) => Math.abs(l) > 0.1),
        'the reference must carry audio, or the comparison is vacuous');

    for (const name of ['int16-every-high-nibble-flag-set', 'int16-no-ptp']) {
        const v = byName(name);
        assert.notStrictEqual(v.expect.format_byte, byName('int16-4-frames').expect.format_byte,
            `${name} must actually differ in its flag nibble`);
        const got = decodeOne(v);
        assert.strictEqual(got.frames, reference.frames, `${name}: flags changed the frame count`);
        assert.deepStrictEqual(got.samples, reference.samples,
            `${name}: flags changed the decoded audio`);
    }
    console.log('✔ Three flag nibbles, one decode arm, byte-identical output.\n');
}

// Test 4: formats whose decoder this build does not carry.
//
// Opus and FLAC are legal on the wire. This kernel has neither decoder, so the only
// correct outcome is to drop — a fall-through to a PCM arm would push a compressed
// frame into the ring as full-scale noise.
console.log('Test 4: Opus and FLAC never reach the ring as samples');
{
    for (const name of ['opus-payload', 'flac-payload']) {
        const got = decodeOne(byName(name));
        assert.strictEqual(got.frames, 0, `${name} must not reach the ring as PCM`);
    }
    console.log('✔ Compressed payloads dropped rather than misread.\n');
}

// Test 5: malformed and unassigned input.
//
// The two cases worth naming: `format-nibble-7` carries a *valid int16 payload*
// behind an unassigned format nibble, so anything that defaults to int16 on an
// unknown format plays it; and `header-only-no-payload` is a well-formed header
// with nothing behind it, which must not underflow a length calculation.
console.log('Test 5: malformed and unassigned packets are refused and counted');
{
    for (const v of fixture.rejects) {
        const kernel = new FatKernel(RING);
        kernel.push_packet(raw(v));
        assert.strictEqual(kernel.get_buffered_samples(), 0,
            `${v.name} must not produce samples (${v.reason})`);
        assert.strictEqual(kernel.get_dropped_packets(), 1,
            `${v.name} must be counted as dropped, or the health strip cannot say why it is silent`);
        assert.strictEqual(kernel.get_underruns(), 0,
            `${v.name}: a rejected packet is not an underrun`);
    }
    console.log(`✔ ${fixture.rejects.length} reject vectors dropped and counted.\n`);
}

// Test 6: truncation at every offset, over every vector.
//
// The original stress test injected random malformed buffers at a fabricated header
// layout that matched neither the wire nor its own decoder, and then reported "zero
// crashes" — a claim about a decoder nothing shipped. Exhaustive truncation of real
// packets is both stronger and deterministic: every prefix of every golden vector
// goes in, and the kernel must neither produce a partial frame nor read past the
// end.
console.log('Test 6: every prefix of every golden vector is handled');
{
    let prefixes = 0;
    for (const v of fixture.vectors) {
        const bytes = raw(v);
        const stride = v.expect.frame_count ? v.expect.payload_len / v.expect.frame_count : 0;
        for (let len = 0; len < bytes.length; len++) {
            const kernel = new FatKernel(RING);
            kernel.push_packet(bytes.subarray(0, len));
            const frames = kernel.get_buffered_samples();
            prefixes++;
            if (len < 32) {
                assert.strictEqual(frames, 0, `${v.name}: ${len} bytes is short of the header`);
                continue;
            }
            if (!stride) {
                assert.strictEqual(frames, 0, `${v.name}: a non-PCM prefix must stay out of the ring`);
                continue;
            }
            assert.strictEqual(frames, Math.floor((len - 32) / stride),
                `${v.name}: ${len} bytes must yield only whole frames`);
        }
    }
    console.log(`✔ ${prefixes} truncated packets, no partial frames, no out-of-bounds read.\n`);
}

console.log('=============================================================');
console.log('🚀 ALL GOLDEN WIRE-VECTOR CHECKS PASSED (6/6)');
console.log('=============================================================\n');
