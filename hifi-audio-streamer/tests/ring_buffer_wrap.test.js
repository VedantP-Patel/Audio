import assert from 'assert';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';
import { RingBuffer } from '../src/audio/RingBuffer.ts';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

console.log('\n── main-thread → worklet packet ring ──\n');

const HEADER = 256;          // 64 Int32 slots, as `isHeader64` lays out
const IDX_WRITE_HEAD = 0;
const IDX_READ_TAIL = 16;

function makeRing(payloadCapacity) {
    const sab = new SharedArrayBuffer(HEADER + payloadCapacity);
    return { sab, ring: new RingBuffer(sab, true), header: new Int32Array(sab, 0, 64) };
}

// 1. The geometry the whole scheme rests on. A byte offset is a free-running
//    32-bit counter reduced modulo the payload capacity, so the counter's wrap at
//    2^32 has to land on offset 0 too — true only when the capacity divides 2^32.
{
    const BAD = 2 * 1024 * 1024 - 256; // what `new SharedArrayBuffer(2 MiB)` used to leave
    assert.notStrictEqual(
        2 ** 32 % BAD,
        0,
        'the arithmetic this check exists for'
    );
    // Concretely: at that capacity every offset jumps by this many bytes at the
    // wrap, and from then on producer and consumer disagree about where each packet
    // begins — a quarter of a megabyte of skew, not a rounding error.
    assert.strictEqual(2 ** 32 % BAD, 524288);

    assert.throws(
        () => makeRing(BAD),
        /power of two/,
        'a non-power-of-two payload capacity must be rejected, not silently accepted'
    );
    assert.throws(() => makeRing(0), /power of two/, 'an empty ring must be rejected');
    assert.throws(() => makeRing(3000), /power of two/);
    for (const good of [4096, 512 * 1024, 2 * 1024 * 1024]) {
        assert.doesNotThrow(() => makeRing(good), `${good} is a power of two`);
    }
    console.log('✔ [1/5] Non-power-of-two capacity rejected at construction (2^32 % 2096896 = ' +
        `${2 ** 32 % BAD}).`);
}

// 2. The receiver's own allocation has to satisfy that. `RingBuffer` throws inside
//    a `try` that falls back to `postMessage`, so a bad edit here would not crash —
//    it would quietly drop the receiver onto the slow path for good.
{
    const src = fs.readFileSync(path.join(__dirname, '../src/main-receiver.ts'), 'utf8');
    const m = src.match(/new SharedArrayBuffer\(([^)]*)\)/);
    assert.ok(m, 'main-receiver.ts must still allocate the ring');
    assert.ok(/^[\d\s+*]+$/.test(m[1]), `SAB size is not a constant expression: ${m[1]}`);
    const total = Function(`"use strict"; return (${m[1]});`)();
    const capacity = total - HEADER;
    assert.ok(capacity > 0 && (capacity & (capacity - 1)) === 0,
        `main-receiver allocates ${total}, leaving a ${capacity}-byte payload, which is not a power of two`);
    // Construction must precede the handoff, or the worklet gets a ring this side
    // rejected and drains a buffer nothing writes to.
    assert.ok(
        src.indexOf('new RingBuffer(sharedBuf, true)') < src.indexOf("type: 'INIT_SHARED_BUFFER'"),
        'the RingBuffer must be constructed before the worklet is told about the buffer'
    );
    console.log(`✔ [2/5] main-receiver.ts allocates ${total} B = 256 B header + ${capacity} B payload (2^${Math.log2(capacity)}).`);
}

// 3. Round-trip across the counters' 2^32 wrap, byte for byte. 4 KiB of ring and a
//    counter seeded 3 KiB short of the wrap, so the boundary is crossed inside the
//    loop rather than after it.
{
    const { ring, header } = makeRing(4096);
    const start = (2 ** 32 - 3000) | 0;
    assert.ok(start < 0, 'the seed must actually be past 2^31, where the int32 goes negative');
    Atomics.store(header, IDX_WRITE_HEAD, start);
    Atomics.store(header, IDX_READ_TAIL, start);

    const reuse = new Uint8Array(2048);
    let crossed = false;
    let n = 0;
    for (let i = 0; i < 400; i++) {
        const len = 64 + (i % 97);
        const pkt = new Uint8Array(len);
        for (let b = 0; b < len; b++) pkt[b] = (i * 31 + b * 7) & 0xff;

        assert.ok(ring.push(pkt), `push ${i} refused with an empty ring`);
        const headAfter = Atomics.load(header, IDX_WRITE_HEAD);
        if (headAfter >= 0 && headAfter < 3000) crossed = true;

        const got = ring.pop(reuse);
        assert.ok(got, `pop ${i} returned null for a packet just pushed`);
        assert.strictEqual(got.length, len, `pop ${i} length`);
        for (let b = 0; b < len; b++) {
            assert.strictEqual(got[b], pkt[b], `pop ${i} byte ${b} across the wrap`);
        }
        n++;
    }
    assert.ok(crossed, 'the 2^32 boundary was never crossed — the test proves nothing');
    assert.strictEqual(ring.pop(reuse), null, 'the ring must be empty afterwards');
    console.log(`✔ [3/5] ${n} packets round-tripped byte-exact across the 2^32 counter wrap.`);
}

// 4. Fullness, the corrupt-prefix skip, and the payload wrap around the end of the
//    ring — the three paths the offset arithmetic can get wrong without the counter
//    going anywhere near 2^32.
{
    const { sab, ring, header } = makeRing(4096);
    const big = new Uint8Array(4092);
    big.fill(0xa5);
    assert.ok(ring.push(big), 'a packet of exactly capacity - 4 must fit');
    assert.strictEqual(ring.push(new Uint8Array(16)), false, 'a full ring must refuse');
    const back = ring.pop();
    assert.strictEqual(back.length, 4092);
    assert.ok(back.every((b) => b === 0xa5), 'the largest packet must survive');

    // Leave the head mid-ring so the next payload straddles the end.
    const filler = new Uint8Array(4000);
    filler.fill(0x11);
    assert.ok(ring.push(filler));
    assert.ok(ring.pop());
    const straddle = new Uint8Array(500);
    for (let i = 0; i < 500; i++) straddle[i] = (i * 13) & 0xff;
    assert.ok(ring.push(straddle));
    const head = Atomics.load(header, IDX_WRITE_HEAD);
    assert.ok(head > 4096, 'the payload must have wrapped for this case to mean anything');
    const gotStraddle = ring.pop();
    assert.strictEqual(gotStraddle.length, 500);
    for (let i = 0; i < 500; i++) assert.strictEqual(gotStraddle[i], (i * 13) & 0xff, `straddling byte ${i}`);

    // A length prefix larger than the ring: the reader must resynchronise by four
    // bytes rather than trusting it and skipping past the writer. Written straight
    // into the payload region, which is what a torn or corrupted write looks like.
    const raw = new Uint8Array(sab, HEADER);
    const tailBefore = Atomics.load(header, IDX_READ_TAIL);
    Atomics.store(header, IDX_WRITE_HEAD, tailBefore + 4 + 1024);
    const off = (tailBefore >>> 0) & 4095;
    raw[off] = 0xff;
    raw[(off + 1) & 4095] = 0xff;
    raw[(off + 2) & 4095] = 0xff;
    raw[(off + 3) & 4095] = 0x7f;
    assert.strictEqual(ring.pop(), null, 'an impossible length must not yield a packet');
    assert.strictEqual(
        (Atomics.load(header, IDX_READ_TAIL) - tailBefore) | 0,
        4,
        'an over-long prefix must advance the tail by exactly the prefix'
    );
    console.log('✔ [4/5] Full ring refuses, capacity-4 packet fits, straddling payload exact, bad prefix resyncs by 4.');
}

// 5. The push path allocates nothing. It runs on the main thread once per arriving
//    packet — ~840 a second at the sender's worst case — and used to build a 4-byte
//    `Uint8Array` and a `DataView` over it every time, purely to hold the prefix.
{
    const { ring } = makeRing(64 * 1024);
    const RealU8 = globalThis.Uint8Array;
    const RealDV = globalThis.DataView;
    let allocs = 0;
    // `subarray` and `set` use the intrinsic rather than this binding, so only a
    // literal `new Uint8Array(...)` in the module's own code is counted.
    globalThis.Uint8Array = class extends RealU8 {
        constructor(...a) { allocs++; super(...a); }
    };
    globalThis.DataView = class extends RealDV {
        constructor(...a) { allocs++; super(...a); }
    };
    try {
        const pkt = new RealU8(500);
        pkt.fill(7);
        const reuse = new RealU8(2048);
        for (let i = 0; i < 10000; i++) {
            assert.ok(ring.push(pkt), `push ${i}`);
            assert.ok(ring.pop(reuse), `pop ${i}`);
        }
    } finally {
        globalThis.Uint8Array = RealU8;
        globalThis.DataView = RealDV;
    }
    assert.strictEqual(allocs, 0, `10,000 push/pop pairs allocated ${allocs} objects`);
    console.log('✔ [5/5] 10,000 push + pop(reuse) pairs allocate nothing (was ~2 objects per push).');
}

console.log('\n=============================================================');
console.log('🚀 ALL RING BUFFER CHECKS PASSED (5/5)');
console.log('=============================================================\n');
