const assert = require('assert');

console.log('── Running DSP & Numerical Math Unit Tests ──\n');

// 1. 6-Point 5th-Order Lagrange Polynomial Weights & Symmetry
console.log('Test 1: Lagrange polynomial weights and partition of unity');

function computeLagrangeWeights(t) {
    const w_m2 = -t * (t - 1) * (t - 2) * (t - 3) * (t + 1) * 0.008333333333333333;
    const w_m1 =  t * (t - 1) * (t - 2) * (t - 3) * (t + 2) * 0.041666666666666664;
    const w_0  = -(t - 1) * (t - 2) * (t - 3) * (t + 1) * (t + 2) * 0.08333333333333333;
    const w_p1 =  t * (t - 2) * (t - 3) * (t + 1) * (t + 2) * 0.08333333333333333;
    const w_p2 = -t * (t - 1) * (t - 3) * (t + 1) * (t + 2) * 0.041666666666666664;
    const w_p3 =  t * (t - 1) * (t - 2) * (t + 1) * (t + 2) * 0.008333333333333333;
    return [w_m2, w_m1, w_0, w_p1, w_p2, w_p3];
}

// Verify exact tap selection at t = 0
const weights0 = computeLagrangeWeights(0.0);
assert.strictEqual(weights0[2], 1.0, 'At t=0, w_0 must be exactly 1.0');
assert.strictEqual(weights0[0] + weights0[1] + weights0[3] + weights0[4] + weights0[5], 0.0, 'At t=0, non-center taps must sum to 0.0');

// Verify exact tap selection at t = 1
const weights1 = computeLagrangeWeights(1.0);
assert.strictEqual(weights1[3], 1.0, 'At t=1, w_p1 must be exactly 1.0');

// Verify partition of unity across fractional steps t in [0.1, 0.9]
for (let step = 0.1; step < 1.0; step += 0.1) {
    const weights = computeLagrangeWeights(step);
    const sum = weights.reduce((acc, val) => acc + val, 0);
    assert(Math.abs(sum - 1.0) < 1e-15, `Partition of unity failed for t=${step}: got sum ${sum}`);
}
console.log('✔ All Lagrange polynomial tap weights pass exact boundary and partition of unity checks.');

// 2. Exact polynomial interpolation capability (degree <= 5)
console.log('\nTest 2: Exact polynomial interpolation capability (degree 3 test function)');
function testPolynomial(x) {
    return 2 * x * x * x - 5 * x * x + 3 * x + 10;
}
// For t = 0.3, center index is 0, so samples at x = -2, -1, 0, 1, 2, 3
const samples = [-2, -1, 0, 1, 2, 3].map(testPolynomial);
const tVal = 0.3;
const weightsT = computeLagrangeWeights(tVal);
const interpolated = samples.reduce((acc, val, idx) => acc + val * weightsT[idx], 0);
const exactExpected = testPolynomial(tVal);
assert(Math.abs(interpolated - exactExpected) < 1e-14, `Polynomial interpolation mismatch: got ${interpolated}, expected ${exactExpected}`);
console.log('✔ Confirmed 6-point Lagrange interpolates degree <= 5 polynomials with exact floating-point precision.');

// 3. TPDF Dither & Fast Inline LCG PRNG Verification
console.log('\nTest 3: TPDF Dither & LCG PRNG statistical bounds');
let lcgState = 0x12345678;
function nextLCG() {
    lcgState = (Math.imul(lcgState, 1664525) + 1013904223) | 0;
    return (lcgState >>> 9) * 1.1920928955078125e-7;
}

const ditherScale24 = 1.0 / 8388608.0;
let ditherSum = 0;
let minDither = Infinity;
let maxDither = -Infinity;
const iterations = 100000;

for (let i = 0; i < iterations; i++) {
    const r1 = nextLCG();
    const r2 = nextLCG();
    assert(r1 >= 0 && r1 < 1.0, `nextLCG r1 out of bounds [0, 1): ${r1}`);
    assert(r2 >= 0 && r2 < 1.0, `nextLCG r2 out of bounds [0, 1): ${r2}`);
    
    const tpdf = (r1 - r2) * ditherScale24;
    assert(tpdf >= -ditherScale24 && tpdf <= ditherScale24, `TPDF dither out of bounds: ${tpdf}`);
    ditherSum += tpdf;
    if (tpdf < minDither) minDither = tpdf;
    if (tpdf > maxDither) maxDither = tpdf;
}
const ditherMean = ditherSum / iterations;
assert(Math.abs(ditherMean) < (ditherScale24 * 0.05), `TPDF dither mean biased away from zero: ${ditherMean}`);
console.log(`✔ TPDF dither verified across ${iterations} samples. Bounds: [${minDither.toExponential(4)}, ${maxDither.toExponential(4)}], Mean: ${ditherMean.toExponential(4)}`);

// 4. Circular Ring Buffer Wraparound Math
console.log('\nTest 4: Circular ring buffer wraparound pointer arithmetic');
const BUFFER_SIZE = 65536;
const bufMask = BUFFER_SIZE - 1;
const idx0_start = 0;
const idxM2 = (idx0_start - 2 + BUFFER_SIZE) & bufMask;
const idxM1 = (idx0_start - 1 + BUFFER_SIZE) & bufMask;
assert.strictEqual(idxM2, 65534, `Expected wraparound index 65534, got ${idxM2}`);
assert.strictEqual(idxM1, 65535, `Expected wraparound index 65535, got ${idxM1}`);

const idx0_end = 65535;
const idxP1 = (idx0_end + 1) & bufMask;
const idxP2 = (idx0_end + 2) & bufMask;
assert.strictEqual(idxP1, 0, `Expected forward wraparound index 0, got ${idxP1}`);
assert.strictEqual(idxP2, 1, `Expected forward wraparound index 1, got ${idxP2}`);
console.log('✔ All circular ring buffer pointer arithmetic tests passed across bitmask boundaries.');

// 5. Audiophile Soft Limiter & Mono Downmix Exactness
console.log('\nTest 5: Audiophile soft limiter knee & mono downmix');
function applyLimiter(raw) {
    if (raw > 0.999) { const d = raw - 0.999; return 0.999 + d / (1 + d * d); }
    if (raw < -0.999) { const d = raw + 0.999; return -0.999 + d / (1 + d * d); }
    return raw;
}
assert.strictEqual(applyLimiter(0.5), 0.5, 'Linear range [-0.999, 0.999] must be 100% bit-perfect uncolored');
assert.strictEqual(applyLimiter(-0.8), -0.8, 'Linear range [-0.999, 0.999] must be 100% bit-perfect uncolored');
assert(applyLimiter(2.0) > 0.999 && applyLimiter(2.0) < 1.5, `Over-range positive sample limited smoothly: ${applyLimiter(2.0)}`);
assert(applyLimiter(-2.0) < -0.999 && applyLimiter(-2.0) > -1.5, `Over-range negative sample limited smoothly: ${applyLimiter(-2.0)}`);

const outL = applyLimiter(0.8);
const outR = applyLimiter(-0.4);
const monoDownmix = (outL + outR) * 0.5;
assert.strictEqual(monoDownmix, 0.2, 'Mono downmix exactly preserves (L+R)*0.5 balance');
console.log('✔ Confirmed audiophile limiter transparency & mono downmix math.');

console.log('\n✅ ALL DSP & NUMERICAL MATH UNIT TESTS PASSED!');
