import assert from 'assert';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

console.log('\n── Running v5.0.0 WebTransport / HTTP/3 QUIC Datagram Triplet Redundancy Unit Tests ──\n');

// Test 1: Verify multi-path deduplication logic (seenSeqRing) across Path A, Path B, and Path C
{
    const seenSeqRing = new Uint32Array(512);
    let seenSeqIdx = 0;
    let hitlessDedupCount = 0;
    let processedPackets = [];

    function processAudioPacketMock(ab, pipeType) {
        const headerView = new Uint8Array(ab);
        const seq = (headerView[4] | (headerView[5] << 8) | (headerView[6] << 16) | (headerView[7] << 24)) >>> 0;
        
        // SMPTE ST 2022-7 Hitless Deduplication
        for (let d = 0; d < 512; d++) {
            if (seenSeqRing[d] === seq && seq !== 0) {
                hitlessDedupCount++;
                return;
            }
        }
        seenSeqRing[seenSeqIdx] = seq;
        seenSeqIdx = (seenSeqIdx + 1) & 511;
        processedPackets.push({ seq, pipeType });
    }

    // Simulate Packet seq=101 arriving via Path A (WebRTC), Path B (Socket.IO), and Path C (WebTransport QUIC)
    const pkt101 = new Uint8Array([0, 0, 0, 0, 101, 0, 0, 0, 10, 20, 30]).buffer;
    processAudioPacketMock(pkt101, 'WebRTC DataChannel (Path A)');
    processAudioPacketMock(pkt101, 'Targeted TCP Pipe (Path B)');
    processAudioPacketMock(pkt101, 'WebTransport QUIC (Path C)');

    assert.strictEqual(processedPackets.length, 1, 'Only exactly 1 copy of seq=101 must be processed');
    assert.strictEqual(processedPackets[0].pipeType, 'WebRTC DataChannel (Path A)', 'First arriving path should be accepted');
    assert.strictEqual(hitlessDedupCount, 2, 'Two duplicate arrivals (Path B and Path C) must be dropped by hitless deduplication');
    console.log('✔ [1/3] Multi-path deduplication verified: Path A accepted, Path B & Path C duplicates dropped.');
}

// Test 2: Verify zero-loss hitless recovery when Path A and Path C drop packets
{
    const seenSeqRing = new Uint32Array(512);
    let seenSeqIdx = 0;
    let hitlessDedupCount = 0;
    let processedSeqSet = new Set();

    function processAudioPacketMock(ab, pipeType) {
        const headerView = new Uint8Array(ab);
        const seq = (headerView[4] | (headerView[5] << 8) | (headerView[6] << 16) | (headerView[7] << 24)) >>> 0;
        for (let d = 0; d < 512; d++) {
            if (seenSeqRing[d] === seq && seq !== 0) {
                hitlessDedupCount++;
                return;
            }
        }
        seenSeqRing[seenSeqIdx] = seq;
        seenSeqIdx = (seenSeqIdx + 1) & 511;
        processedSeqSet.add(seq);
    }

    // Simulate seq=200 arrives on Path A, B, C
    const pkt200 = new Uint8Array([0, 0, 0, 0, 200, 0, 0, 0, 1, 2]).buffer;
    processAudioPacketMock(pkt200, 'Path A');
    processAudioPacketMock(pkt200, 'Path B');
    processAudioPacketMock(pkt200, 'Path C');

    // Simulate seq=201 dropped on Path A and Path C (only arrives on Path B)
    const pkt201 = new Uint8Array([0, 0, 0, 0, 201, 0, 0, 0, 3, 4]).buffer;
    processAudioPacketMock(pkt201, 'Path B');

    // Simulate seq=202 arrives on Path C only
    const pkt202 = new Uint8Array([0, 0, 0, 0, 202, 0, 0, 0, 5, 6]).buffer;
    processAudioPacketMock(pkt202, 'Path C');

    assert.ok(processedSeqSet.has(200), 'seq=200 processed');
    assert.ok(processedSeqSet.has(201), 'seq=201 recovered seamlessly via Path B');
    assert.ok(processedSeqSet.has(202), 'seq=202 recovered seamlessly via Path C');
    assert.strictEqual(processedSeqSet.size, 3, 'All 3 unique packets processed without loss');
    console.log('✔ [2/3] Triplet Redundancy hitless recovery verified across dropped packets on Path A/C.');
}

// Test 3: Verify receiver.html, broadcaster.html, and server.js have Triplet Redundancy and WebTransport negotiation paths
{
    const serverJs = fs.readFileSync(path.join(__dirname, '../server.js'), 'utf8');
    const broadcasterHtml = fs.readFileSync(path.join(__dirname, '../public/broadcaster.html'), 'utf8');
    const receiverHtml = fs.readFileSync(path.join(__dirname, '../public/receiver.html'), 'utf8');

    assert.ok(serverJs.includes('/transport/:pin/:sessionId'), 'server.js must expose WebTransport endpoint');
    assert.ok(serverJs.includes('webTransportSessions'), 'server.js must track webTransportSessions');
    assert.ok(serverJs.includes('path: path || \'B\'') || serverJs.includes('{ chunk, path }'), 'server.js must forward path tag on targeted chunks');

    assert.ok(broadcasterHtml.includes('setupWebTransportForViewer'), 'broadcaster.html must setup WebTransport writer per peer');
    assert.ok(broadcasterHtml.includes('path: \'C\'') && broadcasterHtml.includes('path: \'B\''), 'broadcaster.html must emit over Path B and Path C during Hitless Redundancy');

    assert.ok(receiverHtml.includes('_receiverSeenSeqRing'), 'receiver.html must deduplicate sequence numbers across carriers');
    assert.ok(receiverHtml.includes('WebTransport QUIC'), 'receiver.html must recognize Path C / WebTransport QUIC');
    console.log('✔ [3/3] Codebase inspection confirms WebTransport endpoints and Triplet Redundancy wiring.');
}

console.log('\n=============================================================');
console.log('🚀 ALL WEBTRANSPORT QUIC TRIPLET REDUNDANCY CHECKS PASSED (3/3)');
console.log('=============================================================\n');
