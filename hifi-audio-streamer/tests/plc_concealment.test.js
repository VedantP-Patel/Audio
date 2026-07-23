import { readFileSync } from 'fs';
import { resolve, dirname } from 'path';
import { fileURLToPath } from 'url';
import assert from 'assert';

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);
const pcmPlayerCode = readFileSync(resolve(__dirname, '../public/pcm-player.js'), 'utf8');

// Mock DOM/AudioWorklet environment
global.sampleRate = 48000;
let registeredClass = null;
global.registerProcessor = (name, cls) => { registeredClass = cls; };
class AudioWorkletProcessor {
    constructor() {
        this.port = { postMessage: () => {} };
    }
}
global.AudioWorkletProcessor = AudioWorkletProcessor; global.PathCoordinator = class { constructor() {} processQoS() {} evaluateMetrics() {} consumeStats() { return {}; } }; global.AudioCrypto = class { constructor() {} static from_key() { return new global.AudioCrypto(); } decrypt_frame() { return false; } };

// Evaluate the file directly to get the HighFidelityPCMPlayer class
{
    const fn = new Function('AudioWorkletProcessor', 'registerProcessor', 'sampleRate', `
        ${pcmPlayerCode.replace(/import .*/g, '')}
    `);
    fn(AudioWorkletProcessor, global.registerProcessor, global.sampleRate);
}

const HighFidelityPCMPlayer = registeredClass;

function generateSine(freq, sampleRate, frames, phase = 0) {
    const data = new Float32Array(frames);
    for (let i = 0; i < frames; i++) {
        data[i] = Math.sin(2 * Math.PI * freq * i / sampleRate + phase);
    }
    return data;
}

async function runTest() {
    console.log('--- WOLA PLC Concealment Test ---');
    const player = new HighFidelityPCMPlayer();
    
    const freq = 1000;
    const packetFrames = 480; // 10ms
    
    // Feed 3 good packets to build history
    const data1 = generateSine(freq, 48000, packetFrames, 0);
    const data2 = generateSine(freq, 48000, packetFrames, data1.length * 2 * Math.PI * freq / 48000);
    const data3 = generateSine(freq, 48000, packetFrames, (data1.length + data2.length) * 2 * Math.PI * freq / 48000);
    
    player.expectedSequence = 1;
    player.writeQueuedItem({ type: 'pcm', left: data1, right: data1, len: packetFrames });
    player.expectedSequence = 2;
    player.writeQueuedItem({ type: 'pcm', left: data2, right: data2, len: packetFrames });
    player.expectedSequence = 3;
    player.writeQueuedItem({ type: 'pcm', left: data3, right: data3, len: packetFrames });
    
    player.expectedSequence = 4;
    
    player.packetQueue.set(5, { type: 'pcm', left: new Float32Array(packetFrames), right: new Float32Array(packetFrames), len: packetFrames });
    player.drainPacketQueue(0);
    
    const bufMask = player.BUFFER_SIZE - 1;
    let energy = 0;
    for (let i = 0; i < packetFrames; i++) {
        const idx = (1440 + i) & bufMask;
        energy += player.ringL[idx] * player.ringL[idx];
    }
    
    assert(energy > 10, 'WOLA PLC produced zero/low energy (dip)');
    
    const lastGood = player.ringL[1439 & bufMask];
    const firstSynth = player.ringL[1440 & bufMask];
    
    // For a 1kHz sine at 48kHz, max delta between adjacent samples is ~0.13.
    // The previous packet ended exactly at a zero-crossing. So firstSynth should be 0.
    assert(Math.abs(firstSynth - 0) < 0.05, 'Discontinuity at PLC start boundary, expected near 0');
    
    console.log('✅ WOLA PLC crossfade synthesized successfully without gap.');
    console.log('Energy of concealed frame:', energy.toFixed(2));
}

runTest().catch(err => {
    console.error(err);
    process.exit(1);
});
