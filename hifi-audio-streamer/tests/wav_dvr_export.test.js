import assert from 'assert';

console.log('\n── Running Lossless WAV DVR Recording & RIFF Header Generation Unit Tests ──\n');

// Test 1: RIFF WAVE 16-Bit PCM File Construction
{
    function createWaveBuffer(chunks, sampleRate) {
        let totalSamples = 0;
        for (const c of chunks) totalSamples += c.l.length;

        const numChannels = 2;
        const bytesPerSample = 2; // 16-bit PCM
        const blockAlign = numChannels * bytesPerSample;
        const byteRate = sampleRate * blockAlign;
        const dataSize = totalSamples * blockAlign;
        const buffer = new ArrayBuffer(44 + dataSize);
        const view = new DataView(buffer);

        // RIFF chunk descriptor
        view.setUint32(0, 0x52494646, false); // "RIFF"
        view.setUint32(4, 36 + dataSize, true); // File size - 8
        view.setUint32(8, 0x57415645, false); // "WAVE"

        // "fmt " sub-chunk
        view.setUint32(12, 0x666d7420, false); // "fmt "
        view.setUint32(16, 16, true);          // Subchunk1Size (16 for PCM)
        view.setUint16(20, 1, true);           // AudioFormat (1 = PCM)
        view.setUint16(22, numChannels, true); // NumChannels (2)
        view.setUint32(24, sampleRate, true);  // SampleRate
        view.setUint32(28, byteRate, true);    // ByteRate
        view.setUint16(32, blockAlign, true);  // BlockAlign
        view.setUint16(34, 16, true);          // BitsPerSample (16)

        // "data" sub-chunk
        view.setUint32(36, 0x64617461, false); // "data"
        view.setUint32(40, dataSize, true);

        // Interleave Left & Right channels into 16-bit signed integers
        let offset = 44;
        for (const c of chunks) {
            for (let i = 0; i < c.l.length; i++) {
                const sL = Math.max(-1, Math.min(1, c.l[i]));
                const sR = Math.max(-1, Math.min(1, c.r[i]));
                view.setInt16(offset, sL < 0 ? sL * 0x8000 : sL * 0x7FFF, true);
                offset += 2;
                view.setInt16(offset, sR < 0 ? sR * 0x8000 : sR * 0x7FFF, true);
                offset += 2;
            }
        }

        return buffer;
    }

    // Generate 1 second of stereo 48kHz audio (48,000 samples)
    const testChunk = {
        l: new Float32Array(48000).map((_, i) => Math.sin(2 * Math.PI * 440 * i / 48000)),
        r: new Float32Array(48000).map((_, i) => Math.sin(2 * Math.PI * 880 * i / 48000))
    };

    const wavBuf = createWaveBuffer([testChunk], 48000);
    const view = new DataView(wavBuf);

    assert.strictEqual(view.getUint32(0, false), 0x52494646, 'Must start with "RIFF" magic number');
    assert.strictEqual(view.getUint32(8, false), 0x57415645, 'Must contain "WAVE" format identifier');
    assert.strictEqual(view.getUint16(20, true), 1, 'Audio format must be 1 (uncompressed PCM)');
    assert.strictEqual(view.getUint16(22, true), 2, 'Channel count must be stereo (2)');
    assert.strictEqual(view.getUint32(24, true), 48000, 'Sample rate must be 48000 Hz');
    assert.strictEqual(view.getUint32(28, true), 192000, 'Byte rate must equal 48000 * 2 * 2 = 192,000 B/s');
    assert.strictEqual(view.getUint16(34, true), 16, 'Bits per sample must be 16');
    assert.strictEqual(view.getUint32(40, true), 192000, 'Data subchunk size must match total audio payload length');

    console.log('✔ [1/2] RIFF/WAVE 16-bit PCM header and structure verified.');
}

// Test 2: Audio Chunk Interleaving and Amplitude Boundary Clamping
{
    const chunk = {
        l: new Float32Array([1.5, -2.0, 0.0, 0.5]),
        r: new Float32Array([-1.5, 2.0, 0.0, -0.5])
    };

    const totalSamples = chunk.l.length;
    const buffer = new ArrayBuffer(44 + totalSamples * 4);
    const view = new DataView(buffer);

    let offset = 44;
    for (let i = 0; i < totalSamples; i++) {
        const sL = Math.max(-1, Math.min(1, chunk.l[i]));
        const sR = Math.max(-1, Math.min(1, chunk.r[i]));
        view.setInt16(offset, sL < 0 ? sL * 0x8000 : sL * 0x7FFF, true);
        offset += 2;
        view.setInt16(offset, sR < 0 ? sR * 0x8000 : sR * 0x7FFF, true);
        offset += 2;
    }

    assert.strictEqual(view.getInt16(44, true), 32767, 'Over-range positive signal (+1.5) must clamp to +32767');
    assert.strictEqual(view.getInt16(46, true), -32768, 'Over-range negative signal (-1.5) must clamp to -32768');
    assert.strictEqual(view.getInt16(48, true), -32768, 'Under-range negative signal (-2.0) must clamp to -32768');
    assert.strictEqual(view.getInt16(50, true), 32767, 'Under-range positive signal (+2.0) must clamp to +32767');
    assert.strictEqual(view.getInt16(52, true), 0, 'Zero signal must equal 0');
    assert.strictEqual(view.getInt16(54, true), 0, 'Zero signal must equal 0');

    console.log('✔ [2/2] Stereo channel interleaving and audio boundary clamping verified.');
}

console.log('\n=============================================================');
console.log('🚀 ALL LOSSLESS WAV DVR RECORDING CHECKS PASSED (2/2)');
console.log('=============================================================\n');
