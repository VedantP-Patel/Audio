const assert = require('assert');
const {
    FORMAT_TAGS,
    unpackInt24,
    packInt24,
    packSampleRateCode,
    unpackSampleRateCode,
    checkSequenceDiff
} = require('../public/pcm-formats.js');

console.log('── Running PCM Roundtrip Unit Tests ──\n');

// 1. int24 Packing & Little-Endian Sign-Extended Unpacking
console.log('Test 1: int24 roundtrip and sign extension');
const testFloats = [
    -1.0,           // -8388608 (0x800000)
    1.0,            //  8388607 (0x7FFFFF)
    0.0,            //  0
    -0.5,           // -4194304
    0.5,            //  4194304
    -0.00012345,
    0.00012345
];

for (const val of testFloats) {
    const [b0, b1, b2] = packInt24(val);
    const unpacked = unpackInt24(b0, b1, b2);
    const tolerance = 1.0 / 8388608.0;
    const diff = Math.abs(val - unpacked);
    assert(diff <= tolerance, `int24 mismatch for ${val}: got ${unpacked} (diff: ${diff})`);
}
console.log('✔ All int24 roundtrip tests passed without precision loss or sign bit corruption.');

// Verify that old buggy unpack (b0 | (b1 << 8) | ((b2 << 24) >> 16)) fails on negative values like -0.5
const [nb0, nb1, nb2] = packInt24(-0.5);
const oldBuggyUnpack = (nb0 | (nb1 << 8) | ((nb2 << 24) >> 16)) * (1.0 / 8388608.0);
assert.notStrictEqual(oldBuggyUnpack, -0.5, 'Verified old buggy unpack produced corrupted values for negative int24');
console.log('✔ Confirmed old buggy int24 unpack formula fails correctly in assertions.');

// 2. Exact Sample Rate Code Storage & Retrieval (no /10 truncation)
console.log('\nTest 2: sampleRateCode exact 24-bit roundtrip');
const testRates = [44056, 44100, 48000, 88200, 96000, 192000, 384000, 768000];
for (const rate of testRates) {
    const code = packSampleRateCode(rate);
    const b1 = code & 0xFF;
    const b2 = (code >> 8) & 0xFF;
    const b3 = (code >> 16) & 0xFF;
    const restored = unpackSampleRateCode(b1, b2, b3);
    assert.strictEqual(restored, rate, `Sample rate mismatch for ${rate}: got ${restored}`);
}
console.log('✔ All sampleRateCode exact roundtrip tests passed (including odd USB DAC rates like 44056 Hz).');

// 3. Modular Sequence Number Wraparound (uint32 0xFFFFFFFF -> 0)
console.log('\nTest 3: uint32 sequence wraparound modular arithmetic');
const uint32Max = 0xFFFFFFFF; // 4294967295
// Stepping forward across boundary: expected is 0xFFFFFFFF, received is 0
const diffWrapForward = checkSequenceDiff(0, uint32Max);
assert.strictEqual(diffWrapForward, 1, `Expected step of 1 across uint32 boundary, got ${diffWrapForward}`);

// Stepping backward across boundary: expected is 0, received is 0xFFFFFFFF
const diffWrapBackward = checkSequenceDiff(uint32Max, 0);
assert.strictEqual(diffWrapBackward, -1, `Expected step of -1 across uint32 boundary, got ${diffWrapBackward}`);

// Normal consecutive difference
const diffNormal = checkSequenceDiff(105, 100);
assert.strictEqual(diffNormal, 5, `Expected difference 5, got ${diffNormal}`);

console.log('✔ All sequence modular arithmetic tests passed around uint32 wraparound boundary.');
console.log('\n✅ ALL PCM ROUNDTRIP UNIT TESTS PASSED!');
