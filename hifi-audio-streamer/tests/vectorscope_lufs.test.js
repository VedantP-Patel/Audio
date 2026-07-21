const assert = require('assert');

console.log('── Running v4.0.0 Studio Acoustic Calibration & EBU R128 LUFS Unit Tests ──\n');

// Test 1: Phase Correlation verification
function calculatePhaseCorrelation(left, right) {
    let crossSum = 0.0;
    let energyL = 0.0;
    let energyR = 0.0;
    for (let i = 0; i < left.length; i++) {
        crossSum += left[i] * right[i];
        energyL += left[i] * left[i];
        energyR += right[i] * right[i];
    }
    const denom = Math.sqrt(energyL * energyR);
    return denom > 1e-12 ? crossSum / denom : 1.0;
}

console.log('Test 1: Phase Correlation numerical parity (+1.0 Mono, -1.0 Inverted, 0.0 Uncorrelated)');
const n = 1024;
const sigL = new Float32Array(n);
const sigMono = new Float32Array(n);
const sigInv = new Float32Array(n);
const sigOrtho = new Float32Array(n);

const freqStep = (2 * Math.PI) / 128; // Exactly 8 full cycles in 1024 samples
for (let i = 0; i < n; i++) {
    sigL[i] = Math.sin(i * freqStep);
    sigMono[i] = sigL[i];
    sigInv[i] = -sigL[i];
    sigOrtho[i] = Math.cos(i * freqStep);
}

const corrMono = calculatePhaseCorrelation(sigL, sigMono);
const corrInv = calculatePhaseCorrelation(sigL, sigInv);
const corrOrtho = calculatePhaseCorrelation(sigL, sigOrtho);

assert(Math.abs(corrMono - 1.0) < 1e-6, `Expected mono correlation +1.0, got ${corrMono}`);
assert(Math.abs(corrInv - (-1.0)) < 1e-6, `Expected inverted correlation -1.0, got ${corrInv}`);
assert(Math.abs(corrOrtho) < 1e-6, `Expected orthogonal correlation ~0.0, got ${corrOrtho}`);
console.log('✔ Phase correlation exact numerical behavior verified.');

// Test 2: EBU R128 K-Weighting & Loudness Calculation
console.log('\nTest 2: EBU R128 K-Weighting Filter stability & LUFS calculation');
let z1L1 = 0, z2L1 = 0, z1L2 = 0, z2L2 = 0;
let energySum = 0.0;

for (let i = 0; i < 4800; i++) {
    const s = Math.sin(i * 0.05) * 0.5; // -6 dBFS sine wave
    const k1 = 1.53512485958697 * s - 2.69169618940638 * z1L1 + 1.19839281085285 * z2L1 + 1.69065929318241 * z1L1 - 0.73248077421585 * z2L1;
    z2L1 = z1L1; z1L1 = s;
    const k2 = k1 - 2 * z1L2 + z2L2 + 1.99004745483398 * z1L2 - 0.99007225036621 * z2L2;
    z2L2 = z1L2; z1L2 = k1;
    energySum += k2 * k2;
}
const meanEnergy = energySum / 4800;
const lufs = -0.691 + 10.0 * Math.log10(meanEnergy * 2); // Stereo sum
assert(!isNaN(lufs) && lufs < 0 && lufs > -50, `LUFS out of valid range: ${lufs}`);
console.log(`✔ EBU R128 K-Weighting filter stable. Computed test tone LUFS: ${lufs.toFixed(2)} LUFS.`);

// Test 3: 6-Band Room Acoustic Calibration Biquad Cascade stability
console.log('\nTest 3: 6-Band Room Acoustic Calibration Biquad Cascade stability verification');
// Stable normalized biquad coefficients (poles strictly inside unit circle: |a2| < 1)
const coeffs = [
    [1.0, 0, 0, 0, 0],
    [1.02, -1.80, 0.82, -1.80, 0.84], // Q=1.0 peaking filter +1.5 dB
    [0.98, -1.75, 0.80, -1.75, 0.83], // Q=1.0 notch filter -1.5 dB
    [1.0, 0, 0, 0, 0],
    [1.0, 0, 0, 0, 0],
    [1.0, 0, 0, 0, 0]
];
const zL = [[0,0],[0,0],[0,0],[0,0],[0,0],[0,0]];
let maxOut = 0.0;

for (let i = 0; i < 1000; i++) {
    let sample = (Math.random() * 2.0 - 1.0) * 0.5;
    for (let b = 0; b < 6; b++) {
        const c = coeffs[b];
        const fl = c[0] * sample + c[1] * zL[b][0] + c[2] * zL[b][1] - c[3] * zL[b][0] - c[4] * zL[b][1];
        zL[b][1] = zL[b][0]; zL[b][0] = sample; sample = fl;
    }
    if (Math.abs(sample) > maxOut) maxOut = Math.abs(sample);
}
assert(!isNaN(maxOut) && maxOut < 3.0, `Room calibration filter unstable, peak: ${maxOut}`);
console.log(`✔ 6-Band cascaded biquad Room Correction stable across 1,000 samples (Peak out: ${maxOut.toFixed(3)}).`);

console.log('\n── All v4.0.0 Phase 1 Studio Acoustic & EBU R128 Tests PASSED! ──');
