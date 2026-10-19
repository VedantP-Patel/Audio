/**
 * Packet-loss concealment in the browser receiver, checked against the shipped bundle.
 *
 * This file used to be two `console.log` lines — a banner and the sentence "PLC
 * concealment now handled natively within FatKernel WebAssembly", asserting nothing.
 * The sentence was also false: until C6/M7 the underrun path in `fat_kernel.rs` was
 * `output_l.fill(0.0)` plus a counter bump, so every gap was bounded by two
 * full-amplitude discontinuities and there was no concealment in the browser at all.
 * A test that prints a claim is worse than no test, because the suite counts it.
 *
 * The Rust unit tests in `dsp-kernel/src/fat_kernel.rs` cover the same behaviour inside
 * the crate. This one covers `public/dsp-kernel.wasm` — the artifact the page loads —
 * so a build that ships a stale bundle fails here rather than in a listener's ears.
 */

import assert from 'node:assert';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { initSync, FatKernel } from '../public/dsp-kernel.mjs';

const __dirname = dirname(fileURLToPath(import.meta.url));
initSync({ module: readFileSync(join(__dirname, '../public/dsp-kernel.wasm')) });

console.log('── Running Burg PLC Concealment Verification (shipped bundle) ──\n');

const SAMPLE_RATE = 48000;
const QUANTUM = 128;
/** 5 ms at 48 kHz, in frames: what the worklet hands in as `target_count`. */
const TARGET = 240;

/**
 * A cleartext float32 packet carrying a 440 Hz tone at half scale.
 *
 * Silence would pass a broken concealer — the existing wire-format helpers send a
 * sine that is fine for authentication tests but this suite has to be able to tell
 * "the predictor continued the waveform" from "the buffer was zeroed", so the
 * signal has to be non-trivial and its continuation has to be predictable.
 */
function tonePacket(frames, seq, phase) {
    const buf = new Uint8Array(32 + frames * 8);
    const dv = new DataView(buf.buffer);
    buf[0] = 0x90;
    buf[1] = 0x60;
    dv.setUint16(2, seq & 0xffff, false);
    dv.setUint32(4, 0, false);
    dv.setUint32(8, 0x1234abcd, false);
    dv.setUint16(12, 0x1234, false);
    dv.setUint16(14, 4, false);
    // time_us, little endian, 8 bytes — left at 0; this kernel schedules off the ring,
    // not off the stamp.
    buf[24] = 0x01 | 0x20; // float32 | has_ptp
    buf[25] = SAMPLE_RATE & 0xff;
    buf[26] = (SAMPLE_RATE >> 8) & 0xff;
    buf[27] = (SAMPLE_RATE >> 16) & 0xff;
    dv.setUint32(28, Math.floor(seq / 0x10000), false);
    for (let i = 0; i < frames; i++) {
        const s = Math.sin((2 * Math.PI * 440 * (phase + i)) / SAMPLE_RATE) * 0.5;
        dv.setFloat32(32 + i * 8, s, true);
        dv.setFloat32(32 + i * 8 + 4, s, true);
    }
    return buf;
}

/** The block the kernel just rendered, copied out of linear memory. */
function renderedBlock(kernel, wasmMemory) {
    return new Float32Array(wasmMemory.buffer, kernel.get_output_l_ptr(), QUANTUM).slice();
}

// Test 1: the re-prebuffer gate, which this kernel did not have.
//
// S0-7 gave the native ring `playback_started.store(false)` on underrun. The browser
// had no notion of "started", so it resumed on the very next callback whatever the
// ring held — with a 128-frame quantum and a 240-frame target that is ~112 further
// underruns before the ring refills, reported as 112 outages and heard as a buzz
// rather than as one gap.
console.log('Test 1: an underrun re-arms the prebuffer gate');
{
    const kernel = new FatKernel(65536);
    kernel.set_sample_rate(SAMPLE_RATE);

    // Cold start, under target: nothing is released, and it is not an outage either —
    // there was no playback to interrupt.
    kernel.push_packet(tonePacket(QUANTUM, 0, 0));
    kernel.read_audio_block(QUANTUM, TARGET, TARGET, 1.0, false);
    assert.strictEqual(kernel.get_underruns(), 0, 'a cold start is not an outage');
    assert.ok(kernel.get_concealed_frames() > 0, 'the gate conceals rather than idling');

    // Over target: playback starts, and a served block conceals nothing.
    kernel.push_packet(tonePacket(TARGET, 1, QUANTUM));
    const beforeServed = kernel.get_concealed_frames();
    kernel.read_audio_block(QUANTUM, TARGET, TARGET, 1.0, false);
    assert.strictEqual(kernel.get_concealed_frames(), beforeServed,
        'a block served from the ring must not be concealed');
    assert.strictEqual(kernel.get_underruns(), 0, 'nor counted as an outage');

    // Drain it. Exactly one outage, on the running → starved transition.
    for (let i = 0; i < 8; i++) kernel.read_audio_block(QUANTUM, TARGET, TARGET, 1.0, false);
    assert.strictEqual(kernel.get_underruns(), 1,
        'a continuous outage is one outage, however many callbacks it spans');

    // One small packet must not restart playback: the gate wants a whole target.
    kernel.push_packet(tonePacket(8, 2, 4096));
    kernel.read_audio_block(QUANTUM, TARGET, TARGET, 1.0, false);
    assert.strictEqual(kernel.get_underruns(), 1,
        'the gate held, so the outage was not re-counted');

    // A full target releases it.
    kernel.push_packet(tonePacket(TARGET, 3, 8192));
    const beforeRelease = kernel.get_concealed_frames();
    kernel.read_audio_block(QUANTUM, TARGET, TARGET, 1.0, false);
    assert.strictEqual(kernel.get_concealed_frames(), beforeRelease,
        'once the target is met the gate releases and audio is rendered');
    console.log(`✔ One outage per gap; gate re-armed and released (${kernel.get_concealed_frames()} frames concealed).\n`);
}

// Test 2: a starved block is concealed, not zeroed — and has no DC step.
//
// The two failure modes this distinguishes: `fill(0.0)` (what the browser shipped)
// steps straight to zero, and the old Android `decay *= 0.999` fades to a *constant
// offset* rather than to silence. Both show up as a non-zero mean over the block;
// a predictor continuing an AC waveform does not.
console.log('Test 2: concealment continues the waveform instead of zeroing it');
{
    const wasm = initSync({ module: readFileSync(join(__dirname, '../public/dsp-kernel.wasm')) });
    const kernel = new FatKernel(65536);
    kernel.set_sample_rate(SAMPLE_RATE);

    let phase = 0;
    for (let n = 0; n < 4; n++) {
        kernel.push_packet(tonePacket(TARGET, n, phase));
        phase += TARGET;
    }
    // Render until the ring is dry, so the concealer has a full history of real audio.
    for (let i = 0; i < 7; i++) kernel.read_audio_block(QUANTUM, TARGET, TARGET, 1.0, false);
    const served = renderedBlock(kernel, wasm.memory);
    const servedPeak = served.reduce((m, v) => Math.max(m, Math.abs(v)), 0);
    assert.ok(servedPeak > 0.1, `the reference block must actually carry the tone (peak ${servedPeak})`);

    const beforeStarve = kernel.get_concealed_frames();
    kernel.read_audio_block(QUANTUM, TARGET, TARGET, 1.0, false);
    assert.strictEqual(kernel.get_concealed_frames(), beforeStarve + QUANTUM,
        'a starved quantum concealed exactly one quantum of frames');

    const filled = renderedBlock(kernel, wasm.memory);
    let peak = 0;
    let mean = 0;
    for (const v of filled) {
        peak = Math.max(peak, Math.abs(v));
        mean += v;
    }
    mean /= filled.length;
    assert.ok(peak > 0.05, `the fill must continue the tone, not zero the block (peak ${peak})`);
    assert.ok(peak < 2.0, `the predictor must not diverge (peak ${peak})`);
    assert.ok(Math.abs(mean) < 0.3 * peak,
        `a DC step means a fade-to-offset or a step to zero (mean ${mean}, peak ${peak})`);
    console.log(`✔ Concealed block peaks at ${peak.toFixed(3)} with mean ${mean.toExponential(2)} — AC, no step.\n`);
}

// Test 3: concealed frames are reported, and are not the retired "recovered" counter.
//
// `recoveredPackets` was reported to the page for the life of every session and was
// structurally always zero: nothing in the workspace ever incremented it, and the only
// thing that could have — `xor_recover_batch` — had no caller and no parity stream to
// work from after S0-2. What actually happens to a lost packet is concealment, so that
// is the number the telemetry carries now.
console.log('Test 3: the telemetry counter is live and the dead one is gone');
{
    const kernel = new FatKernel(65536);
    assert.strictEqual(typeof kernel.get_concealed_frames, 'function',
        'get_concealed_frames must be exported to the worklet');
    assert.strictEqual(kernel.recovered_packets, undefined,
        'recovered_packets must not be re-exported: it could only ever read zero');
    assert.strictEqual(typeof kernel.xor_recover_batch, 'undefined',
        'the XOR parity reconstructor has no parity stream to reconstruct from');
    assert.strictEqual(kernel.get_concealed_frames(), 0, 'a fresh kernel has concealed nothing');
    console.log('✔ concealedFrames exported; recovered_packets and xor_recover_batch deleted.\n');
}

console.log('=============================================================');
console.log('🚀 ALL BURG PLC CONCEALMENT CHECKS PASSED (3/3)');
console.log('=============================================================\n');
