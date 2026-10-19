/**
 * TPDF dither, noise shaping and int16/int24 quantisation, measured on the bundle
 * that ships.
 *
 * This file used to `readFileSync` src/audio-worklets/pcm-extractor.ts — a worklet
 * the broadcaster does not load — eval it through `new Function`, and then assert
 * `const hasActiveState = true`. It could not fail. Nothing in it touched the
 * quantiser, which lives in Rust inside public/wasm-pcm-extractor/.
 *
 * What is asserted here instead are properties the ear can hear:
 *   1. dither exists at all — digital silence must not quantise to a dead run of
 *      zeros, or low-level detail is truncated away;
 *   2. it is bounded — flat dither stays inside +/-1 LSB, and the shaped floor
 *      stays inside a few LSB rather than running away (an unclamped 2nd-order
 *      error-feedback loop is not stable);
 *   3. the shaped floor is tilted — quantisation error is pushed out of the band
 *      the ear is most sensitive in, which is the entire reason to shape;
 *   4. it is stochastic — the same input block twice must not give the same bytes,
 *      which is what stops quantisation error from correlating with the signal;
 *   5. it is unbiased — no DC offset smuggled in by the quantiser;
 *   6. it is accurate — a real signal round-trips within a couple of LSB, and
 *      overdrive clamps instead of wrapping, with or without shaping.
 *
 * Every measurement runs in both modes. Shaping is on by default in the shipped
 * kernel, so the `false` half of each pair is the A/B reference and the `true`
 * half is what listeners actually get.
 */

import assert from 'node:assert';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { initSync as initExtractor, ExtractorKernel } from '../public/wasm-pcm-extractor/wasm-pcm-extractor.js';

const __dirname = dirname(fileURLToPath(import.meta.url));

const wasm = initExtractor({
    module: readFileSync(join(__dirname, '../public/wasm-pcm-extractor/wasm-pcm-extractor_bg.wasm')),
});

const RTP_HEADER_SIZE = 32;
const SAMPLE_RATE = 48000;
const SSRC = 0x1234abcd;
const FRAMES = 256;
const MODE_INT16 = 0;
const MODE_INT24 = 4;

console.log('── Running TPDF Dither, Noise Shaping & Quantisation Verification (shipped Wasm) ──\n');

/** Drive one block of `fill(i) -> [l, r]` through a kernel and return the payload. */
function sendBlock(kernel, ptrL, ptrR, fill, bytesPerFrame) {
    // Rebuilt every call: process_block can grow linear memory, which detaches views.
    const l = new Float32Array(wasm.memory.buffer, ptrL, FRAMES);
    const r = new Float32Array(wasm.memory.buffer, ptrR, FRAMES);
    for (let i = 0; i < FRAMES; i++) {
        const [lv, rv] = fill(i);
        l[i] = lv;
        r[i] = rv;
    }
    const len = kernel.process_block(FRAMES, false, 1_000_000);
    assert.strictEqual(len, RTP_HEADER_SIZE + FRAMES * bytesPerFrame,
        'payload length must be exactly frames * bytes-per-frame');
    const packet = new Uint8Array(wasm.memory.buffer, kernel.get_output_ptr(), len).slice();
    return packet.subarray(RTP_HEADER_SIZE);
}

function makeKernel(modeTag, noiseShaping = true) {
    const kernel = new ExtractorKernel(4096, SAMPLE_RATE, modeTag, SSRC);
    kernel.set_noise_shaping(noiseShaping);
    assert.strictEqual(kernel.is_noise_shaping(), noiseShaping);
    return { kernel, ptrL: kernel.get_ring_l_ptr(), ptrR: kernel.get_ring_r_ptr() };
}

/** Interleaved signed 16-bit LE -> array of ints. */
function readInt16(payload) {
    const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
    const out = [];
    for (let i = 0; i < payload.byteLength; i += 2) out.push(view.getInt16(i, true));
    return out;
}

/** Interleaved signed 24-bit LE -> array of ints. */
function readInt24(payload) {
    const out = [];
    for (let i = 0; i < payload.byteLength; i += 3) {
        let v = payload[i] | (payload[i + 1] << 8) | (payload[i + 2] << 16);
        if (v & 0x800000) v -= 0x1000000; // sign extend
        out.push(v);
    }
    return out;
}

// The capture path high-passes at 10 Hz before quantising (a one-pole DC blocker,
// `y[n] = x[n] - x[n-1] + a*y[n-1]`). Its state takes ~764 samples to settle, so
// every measurement below primes the filter first and then measures steady state.
const DC_A = Math.fround(1 - (10 * 2 * Math.PI) / SAMPLE_RATE);
const SETTLE_BLOCKS = 40; // ~13 time constants at 256 frames per block

/** Steady-state gain and phase of the DC blocker at normalised frequency `w`. */
function dcBlockerResponse(w) {
    // H(z) = (1 - z^-1) / (1 - a z^-1), evaluated on the unit circle.
    const cw = Math.cos(w);
    const sw = Math.sin(w);
    const nRe = 1 - cw;
    const nIm = sw;
    const dRe = 1 - DC_A * cw;
    const dIm = DC_A * sw;
    const den = dRe * dRe + dIm * dIm;
    const re = (nRe * dRe + nIm * dIm) / den;
    const im = (nIm * dRe - nRe * dIm) / den;
    return { mag: Math.hypot(re, im), phase: Math.atan2(im, re) };
}

/**
 * Mean power per DFT bin over `kLo..kHi`, by Goertzel.
 *
 * A single periodogram bin of a noise process has 100 % relative standard
 * deviation; averaging ~100 of them brings that to ~10 %, which is what makes the
 * band ratio below a stable assertion rather than a coin flip.
 */
function bandPower(x, kLo, kHi) {
    const n = x.length;
    let total = 0;
    for (let k = kLo; k < kHi; k++) {
        const c = 2 * Math.cos((2 * Math.PI * k) / n);
        let s1 = 0;
        let s2 = 0;
        for (let i = 0; i < n; i++) {
            const s = x[i] + c * s1 - s2;
            s2 = s1;
            s1 = s;
        }
        total += s1 * s1 + s2 * s2 - c * s1 * s2;
    }
    return total / (kHi - kLo);
}

/** `blocks` blocks of digital silence, left channel only, as int16 codes. */
function silentFloorInt16(noiseShaping, blocks) {
    const { kernel, ptrL, ptrR } = makeKernel(MODE_INT16, noiseShaping);
    const out = [];
    for (let b = 0; b < blocks; b++) {
        const samples = readInt16(sendBlock(kernel, ptrL, ptrR, () => [0, 0], 4));
        for (let i = 0; i < FRAMES; i++) out.push(samples[i * 2]);
    }
    return out;
}

// Test 1-2: silence must dither, and the floor must stay bounded — at +/-1 LSB
// flat, and within a few LSB once the error-feedback loop is tilting it. Total
// noise *power* necessarily rises when the error is shaped (|1 - z^-1|^2 peaks at
// +12 dB), so a strict peak of 1 is a property of the unshaped path only. The
// bound still matters: it is what an unstable loop would blow through.
console.log('Test 1: digital silence quantises to a live, bounded dither floor');
for (const [label, shaping, peakBound] of [['flat', false, 1], ['shaped', true, 3]]) {
    const { kernel, ptrL, ptrR } = makeKernel(MODE_INT16, shaping);
    // Two blocks: the first primes the DC blocker, the second is the one measured.
    sendBlock(kernel, ptrL, ptrR, () => [0, 0], 4);
    const samples = readInt16(sendBlock(kernel, ptrL, ptrR, () => [0, 0], 4));

    const nonZero = samples.filter((s) => s !== 0).length;
    assert.ok(nonZero > samples.length * 0.1,
        `${label}: silence must carry dither, not a dead run of zeros (${nonZero}/${samples.length} non-zero). ` +
        'A bare `as i32` cast truncates the whole +/-1 LSB dither away.');

    const peak = Math.max(...samples.map(Math.abs));
    assert.ok(peak >= 1 && peak <= peakBound,
        `${label}: the dither floor on silence must sit in 1..${peakBound} LSB (peak ${peak})`);
    if (!shaping) {
        assert.strictEqual(peak, 1,
            `flat: an unshaped floor must be exactly +/-1 LSB (peak ${peak})`);
    }
    console.log(`✔ ${label}: ${nonZero}/${samples.length} silent samples dithered, peak ${peak} LSB.`);
}
console.log('');

// Test 3: the shaped floor is tilted upward in frequency. This is the whole point
// of the error-feedback loop — `Y = X + D + E*(1 - z^-1)^2` leaves the dither flat
// and high-passes the quantisation error, -17.7 dB at 1 kHz against +5.7 dB at
// 20 kHz on a 48 kHz stream. Measured here on the shipped Wasm, so it covers the
// build as well as the source (the Rust unit test covers the source alone).
console.log('Test 2: the shaped noise floor is tilted out of the sensitive band');
{
    const BLOCKS = 16; // 16 * 256 = 4096 samples => 11.72 Hz bins at 48 kHz
    const [LO, HI] = [[40, 120], [1600, 1720]]; // 469-1406 Hz vs 18.8-20.2 kHz
    const tilt = (shaping) => {
        const x = silentFloorInt16(shaping, BLOCKS);
        assert.strictEqual(x.length, 4096);
        return bandPower(x, HI[0], HI[1]) / bandPower(x, LO[0], LO[1]);
    };
    const shaped = tilt(true);
    const flat = tilt(false);

    assert.ok(flat > 0.7 && flat < 1.4,
        `an unshaped floor must be spectrally flat (HF/LF = ${flat.toFixed(3)})`);
    // Measured 8.5 against 0.99; the thresholds sit at roughly half that so they
    // assert the effect without being a tripwire on the exact coefficients.
    assert.ok(shaped > 4.0,
        `the shaped floor must tilt well above 4x (HF/LF = ${shaped.toFixed(3)})`);
    assert.ok(shaped > 4.0 * flat,
        `shaping barely moved the tilt (${shaped.toFixed(3)} vs ${flat.toFixed(3)})`);
    console.log(`✔ HF/LF noise power: ${shaped.toFixed(2)}x shaped vs ${flat.toFixed(2)}x flat.\n`);
}

// Test 4: the same block twice must not produce the same bytes.
console.log('Test 3: quantisation error is stochastic, not correlated with the signal');
for (const [label, shaping, deltaBound] of [['flat', false, 2], ['shaped', true, 4]]) {
    const { kernel, ptrL, ptrR } = makeKernel(MODE_INT16, shaping);
    // A quarter-scale sine whose period divides the block, so consecutive blocks
    // really are the same input samples in the same phase.
    const sine = (i) => {
        const v = 0.25 * Math.sin((2 * Math.PI * i) / 64);
        return [v, -v];
    };
    for (let n = 0; n < SETTLE_BLOCKS; n++) sendBlock(kernel, ptrL, ptrR, sine, 4);
    const a = readInt16(sendBlock(kernel, ptrL, ptrR, sine, 4));
    const b = readInt16(sendBlock(kernel, ptrL, ptrR, sine, 4));

    let differing = 0;
    for (let i = 0; i < a.length; i++) {
        // Flat: 1 LSB of dither either side of the rounding boundary. Shaped: the
        // same, plus the feedback term, which the kernel clamps at +/-2 LSB — so
        // the bound is still a bound, not an open-ended tolerance.
        assert.ok(Math.abs(a[i] - b[i]) <= deltaBound,
            `${label}: identical input must not move more than the dither allows (${a[i]} vs ${b[i]} at ${i})`);
        if (a[i] !== b[i]) differing++;
    }
    assert.ok(differing > a.length * 0.1,
        `${label}: identical input blocks must quantise differently (${differing}/${a.length} differ); ` +
        'a deterministic quantiser correlates its error with the signal');
    console.log(`✔ ${label}: ${differing}/${a.length} samples differ between two identical blocks.`);
}
console.log('');

// Test 5: no DC offset introduced by the quantiser.
console.log('Test 4: the dither is unbiased (no DC smuggled into the stream)');
for (const [label, shaping] of [['flat', false], ['shaped', true]]) {
    const { kernel, ptrL, ptrR } = makeKernel(MODE_INT16, shaping);
    let sum = 0;
    let count = 0;
    for (let block = 0; block < 32; block++) {
        const samples = readInt16(sendBlock(kernel, ptrL, ptrR, () => [0, 0], 4));
        for (const s of samples) {
            sum += s;
            count++;
        }
    }
    const mean = sum / count;
    // Shaping tilts the error's spectrum; it must not move its mean. A loop that
    // measured its error against the input rather than across the quantiser would
    // show up here as bias, on top of not shaping anything.
    assert.ok(Math.abs(mean) < 0.1,
        `${label}: mean of dithered silence must sit on zero (got ${mean.toFixed(4)} LSB over ${count} samples). ` +
        'Truncation toward zero, or rounding without dither, shows up here as bias.');
    console.log(`✔ ${label}: mean of ${count} dithered silent samples: ${mean.toFixed(4)} LSB.`);
}
console.log('');

// Test 6: a real signal survives quantisation to within a couple of LSB, in both
// integer modes and with the shaper on and off, and full scale does not wrap.
//
// The reference is the input put through the DC blocker's analytic steady-state
// response, not the raw sine: at 375 Hz the 10 Hz high-pass is transparent in
// magnitude but still rotates the phase ~1.5 degrees, which on a half-scale sine
// is several hundred LSB — far more than the quantiser's own error. Comparing
// against the raw sine would either fail or need a tolerance so wide it proved
// nothing. This way the assertion pins the DC blocker's corner frequency too.
//
// The overdrive half of this is the stability check on the shaped loop. A clipped
// sample hands the error-feedback filter an error of arbitrary size unless it is
// clamped, and the loop then rings on it; if either clamp were missing, the codes
// coming back from +/-4.0 full-scale input would leave the legal range here.
console.log('Test 5: signal fidelity and clipping behaviour in int16 and int24');
const W = (2 * Math.PI) / 128; // 375 Hz at 48 kHz
const { mag: DC_MAG, phase: DC_PHASE } = dcBlockerResponse(W);
for (const [label, modeTag, bytesPerFrame, scale, reader] of [
    ['int16', MODE_INT16, 4, 32767, readInt16],
    ['int24', MODE_INT24, 6, 8388607, readInt24],
]) {
  for (const shaping of [false, true]) {
    const { kernel, ptrL, ptrR } = makeKernel(modeTag, shaping);
    const sine = (i) => {
        const v = 0.5 * Math.sin(W * i);
        return [v, v];
    };
    for (let n = 0; n < SETTLE_BLOCKS; n++) sendBlock(kernel, ptrL, ptrR, sine, bytesPerFrame);
    const samples = reader(sendBlock(kernel, ptrL, ptrR, sine, bytesPerFrame));

    let worst = 0;
    let sumSq = 0;
    for (let i = 0; i < FRAMES; i++) {
        const expected = Math.round(0.5 * DC_MAG * Math.sin(W * i + DC_PHASE) * scale);
        // Both channels carry the same signal here.
        for (const got of [samples[i * 2], samples[i * 2 + 1]]) {
            const err = got - expected;
            worst = Math.max(worst, Math.abs(err));
            sumSq += err * err;
        }
    }
    const rms = Math.sqrt(sumSq / (FRAMES * 2));
    // 1 LSB of TPDF dither, 0.5 LSB of rounding, the shaper's own +/-2 LSB
    // feedback term, plus the f32 recurrence's drift (which the 1/(1-a) = 764x
    // integrator gain magnifies at 24 bits).
    const tolerance = Math.max(6, Math.round(scale * 1e-5));
    assert.ok(worst <= tolerance,
        `${label}/${shaping ? 'shaped' : 'flat'}: quantised signal must track the DC-blocked input within ${tolerance} LSB (worst ${worst})`);
    assert.ok(rms <= tolerance / 2,
        `${label}/${shaping ? 'shaped' : 'flat'}: error energy must be dither-sized, not distortion-sized (rms ${rms.toFixed(2)} LSB)`);

    // Beyond full scale the clamp must hold; a wrap would be a full-scale click.
    const loud = reader(sendBlock(kernel, ptrL, ptrR, () => [4.0, -4.0], bytesPerFrame));
    const min = -(scale + 1);
    for (let i = 0; i < FRAMES; i++) {
        assert.ok(loud[i * 2] > 0 && loud[i * 2] <= scale,
            `${label}/${shaping ? 'shaped' : 'flat'}: +4.0 must clamp to positive full scale, not wrap (got ${loud[i * 2]})`);
        assert.ok(loud[i * 2 + 1] < 0 && loud[i * 2 + 1] >= min,
            `${label}/${shaping ? 'shaped' : 'flat'}: -4.0 must clamp to negative full scale, not wrap (got ${loud[i * 2 + 1]})`);
    }
    console.log(`✔ ${label}/${shaping ? 'shaped' : 'flat  '}: worst ${worst} LSB / rms ${rms.toFixed(2)} LSB (tolerance ${tolerance}); overdrive clamps without wrapping.`);
  }
}

console.log('\n=============================================================');
console.log('🚀 ALL TPDF DITHER, NOISE SHAPING & QUANTISATION CHECKS PASSED (5/5)');
console.log('=============================================================\n');
