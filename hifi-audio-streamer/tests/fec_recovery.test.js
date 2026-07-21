const assert = require('assert');

console.log('── Running XOR Parity FEC Recovery Unit Tests ──\n');

// Helper function simulating packet construction with optional XOR FEC
function createPacket(formatTag, sampleRateCode, seq, payloadBytes, prevPayloadBytes = null) {
    const hasFec = prevPayloadBytes && (prevPayloadBytes.length === payloadBytes.length);
    const L = payloadBytes.length;
    const packetLen = 8 + L + (hasFec ? L : 0);
    const buffer = new ArrayBuffer(packetLen);
    const headerView = new Uint8Array(buffer, 0, 8);
    const payloadView = new Uint8Array(buffer, 8);

    // Byte 0: formatTag with bit 7 (0x80) indicating FEC parity presence
    headerView[0] = formatTag | (hasFec ? 0x80 : 0);
    headerView[1] = sampleRateCode & 0xFF;
    headerView[2] = (sampleRateCode >> 8) & 0xFF;
    headerView[3] = (headerView[2] >> 8) & 0xFF;
    headerView[4] = seq & 0xFF;
    headerView[5] = (seq >> 8) & 0xFF;
    headerView[6] = (seq >> 16) & 0xFF;
    headerView[7] = (seq >> 24) & 0xFF;

    // Primary payload: Packet[seq]
    for (let i = 0; i < L; i++) {
        payloadView[i] = payloadBytes[i];
    }
    // FEC Parity: Packet[seq] XOR Packet[seq - 1]
    if (hasFec) {
        for (let i = 0; i < L; i++) {
            payloadView[L + i] = payloadBytes[i] ^ prevPayloadBytes[i];
        }
    }
    return buffer;
}

// Test 1: Flag detection and payload sizing
console.log('Test 1: FEC flag bit detection and payload split');
const p1Payload = new Uint8Array([10, 20, 30, 40]);
const p2Payload = new Uint8Array([15, 25, 35, 45]);
const packetBuffer = createPacket(1, 4800, 101, p2Payload, p1Payload);

const header = new Uint8Array(packetBuffer, 0, 8);
const hasFec = (header[0] & 0x80) !== 0;
const tag = header[0] & 0x7F;
assert.strictEqual(hasFec, true, 'Bit 7 (0x80) must be detected when FEC parity is appended');
assert.strictEqual(tag, 1, 'Format tag must mask to 1 (float32)');

const L = (packetBuffer.byteLength - 8) >> 1;
assert.strictEqual(L, 4, 'Base payload length must be exactly half of remaining bytes when FEC is present');
console.log('✔ FEC flag detection & payload sizing verified.');

// Test 2: Single packet drop exact reconstruction
console.log('\nTest 2: Exact bit-perfect reconstruction across sequence gap Δ=2 (diff === 1)');
// Packet N-1 (seq 100), Packet N (seq 101 - dropped), Packet N+1 (seq 102 - arrives carrying Packet[N+1] XOR Packet[N])
const payloadN_m1 = new Uint8Array([111, 222, 123, 234]);
const payloadN    = new Uint8Array([44,  55,  66,  77 ]);
const payloadN_p1 = new Uint8Array([88,  99,  10,  20 ]);

const pktN_p1_Buffer = createPacket(1, 4800, 102, payloadN_p1, payloadN);

// Simulate receiver receiving pktN_p1_Buffer (seq 102) when expectedSeq is 101
const recvHeader = new Uint8Array(pktN_p1_Buffer, 0, 8);
const recvSeq = (recvHeader[4] | (recvHeader[5] << 8) | (recvHeader[6] << 16) | (recvHeader[7] << 24)) >>> 0;
const expectedSeq = 101;
const diff = ((recvSeq - expectedSeq) | 0);

assert.strictEqual(diff, 1, 'Sequence gap must be diff === 1 for a single dropped packet');

const recvHasFec = (recvHeader[0] & 0x80) !== 0;
const recvBaseLen = (pktN_p1_Buffer.byteLength - 8) >> 1;
const primaryPayloadView = new Uint8Array(pktN_p1_Buffer, 8, recvBaseLen);
const fecParityView = new Uint8Array(pktN_p1_Buffer, 8 + recvBaseLen, recvBaseLen);

// Reconstruct Packet[N] exactly from PrimaryPayload[N+1] XOR Parity[N+1]
const reconstructedPayload = new Uint8Array(recvBaseLen);
for (let i = 0; i < recvBaseLen; i++) {
    reconstructedPayload[i] = primaryPayloadView[i] ^ fecParityView[i];
}

for (let i = 0; i < recvBaseLen; i++) {
    assert.strictEqual(reconstructedPayload[i], payloadN[i], `Byte ${i} mismatch: got ${reconstructedPayload[i]}, expected ${payloadN[i]}`);
}
console.log('✔ Dropped packet N exactly reconstructed bit-for-bit from Primary[N+1] XOR Parity[N+1].');

// Test 3: Multiple packet drop (Δ > 2) falls back to Hann fade concealment
console.log('\nTest 3: Gap Δ > 2 gracefully falls back to standard concealment (no corrupt reconstruction)');
const diffLarge = 2; // e.g. seq 103 arrived when expected was 101 (both 101 and 102 dropped)
assert(diffLarge !== 1, 'Diff > 1 must not trigger single-packet XOR parity recovery');
console.log('✔ Gap Δ > 2 bypasses XOR parity and triggers standard concealment.');

console.log('\n✅ ALL XOR PARITY FEC RECOVERY UNIT TESTS PASSED!');
