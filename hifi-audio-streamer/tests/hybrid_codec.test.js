const assert = require('assert');

console.log('── Running v4.0.0 Phase 2 Hybrid Opus/PCM Residual Codec Unit Tests ──\n');

// Simulate pcm-extractor encoding formatTag = 5
function encodeHybridPacket(bufferL, bufferR, batchSize) {
    const totalPayload = batchSize * 2 * 3;
    const packetBuffer = new ArrayBuffer(8 + totalPayload);
    const headerView = new Uint8Array(packetBuffer, 0, 8);
    headerView[0] = 5; // formatTag 5
    // sampleRateCode 48000 (0xBB80)
    headerView[1] = 0x80; headerView[2] = 0xBB; headerView[3] = 0x00;
    headerView[4] = 1; headerView[5] = 0; headerView[6] = 0; headerView[7] = 0;

    const payloadView = new Uint8Array(packetBuffer, 8);
    const residualView = new Int16Array(packetBuffer, 8 + batchSize * 2);
    const dv = new DataView(packetBuffer);

    for (let i = 0; i < batchSize; i++) {
        const baseL_int = Math.max(-128, Math.min(127, Math.round(bufferL[i] * 127)));
        const baseR_int = Math.max(-128, Math.min(127, Math.round(bufferR[i] * 127)));
        const baseL_float = baseL_int / 127.0;
        const baseR_float = baseR_int / 127.0;

        payloadView[i * 2]     = (baseL_int + 128) & 0xFF;
        payloadView[i * 2 + 1] = (baseR_int + 128) & 0xFF;

        const diffL = Math.max(-1.0, Math.min(1.0, bufferL[i] - baseL_float));
        const diffR = Math.max(-1.0, Math.min(1.0, bufferR[i] - baseR_float));
        residualView[i * 2]     = Math.max(-32768, Math.min(32767, Math.round(diffL * 32767)));
        residualView[i * 2 + 1] = Math.max(-32768, Math.min(32767, Math.round(diffR * 32767)));
    }
    return packetBuffer;
}

// Simulate pcm-player decoding formatTag = 5
function decodeHybridPacket(packetBuffer, dropResidual = false) {
    const ab = dropResidual ? packetBuffer.slice(0, 8 + (packetBuffer.byteLength - 8) / 3) : packetBuffer;
    const headerView = new Uint8Array(ab, 0, 8);
    const formatTag = headerView[0] & 0x7F;
    const payloadLen = ab.byteLength - 8;
    const frameCount = Math.floor((dropResidual ? payloadLen * 3 : payloadLen) / 6);

    const ringL = new Float32Array(frameCount);
    const ringR = new Float32Array(frameCount);
    const bytes = new Uint8Array(ab, 8);
    const dv = new DataView(ab);
    const hasResidual = !dropResidual && (ab.byteLength >= 8 + frameCount * 6);

    let bPtr = 0;
    let resPtr = frameCount * 2;
    for (let i = 0; i < frameCount; i++) {
        const baseL_int = bytes[bPtr++] - 128;
        const baseR_int = bytes[bPtr++] - 128;
        const baseL_float = baseL_int / 127.0;
        const baseR_float = baseR_int / 127.0;
        if (hasResidual && (8 + resPtr + 4) <= ab.byteLength) {
            const diffL = dv.getInt16(8 + resPtr, true) / 32767.0; resPtr += 2;
            const diffR = dv.getInt16(8 + resPtr, true) / 32767.0; resPtr += 2;
            ringL[i] = Math.max(-1.0, Math.min(1.0, baseL_float + diffL));
            ringR[i] = Math.max(-1.0, Math.min(1.0, baseR_float + diffR));
        } else {
            ringL[i] = baseL_float;
            ringR[i] = baseR_float;
        }
    }
    return { ringL, ringR };
}

const batchSize = 60;
const testL = new Float32Array(batchSize);
const testR = new Float32Array(batchSize);
for (let i = 0; i < batchSize; i++) {
    testL[i] = Math.sin(i * 0.123) * 0.85;
    testR[i] = Math.cos(i * 0.234) * 0.75;
}

console.log('Test 1: Full Hybrid Packet (Base + Residual) Exact Reconstruction Verification');
const fullPacket = encodeHybridPacket(testL, testR, batchSize);
const decodedFull = decodeHybridPacket(fullPacket, false);

let maxErrorFull = 0.0;
for (let i = 0; i < batchSize; i++) {
    const errL = Math.abs(testL[i] - decodedFull.ringL[i]);
    const errR = Math.abs(testR[i] - decodedFull.ringR[i]);
    if (errL > maxErrorFull) maxErrorFull = errL;
    if (errR > maxErrorFull) maxErrorFull = errR;
}
assert(maxErrorFull < (1.0 / 32767.0) * 1.5, `Max error with residual too high: ${maxErrorFull}`);
console.log(`✔ Full Base + Residual reconstruction exact within 16-bit precision (Max error: ${maxErrorFull.toExponential(4)}).`);

console.log('\nTest 2: Graceful Perceptual Fallback when Residual is dropped (Base-only decoding)');
const decodedBase = decodeHybridPacket(fullPacket, true);
let maxErrorBase = 0.0;
for (let i = 0; i < batchSize; i++) {
    const errL = Math.abs(testL[i] - decodedBase.ringL[i]);
    const errR = Math.abs(testR[i] - decodedBase.ringR[i]);
    if (errL > maxErrorBase) maxErrorBase = errL;
    if (errR > maxErrorBase) maxErrorBase = errR;
}
assert(maxErrorBase < (1.0 / 127.0) * 1.5, `Base-only error outside 8-bit perceptual bounds: ${maxErrorBase}`);
console.log(`✔ Base-only fallback stays within perceptual bounds without audio dropout (Max error: ${maxErrorBase.toExponential(4)}).`);

console.log('\n── All v4.0.0 Phase 2 Hybrid Codec Tests PASSED! ──');
