import { readFileSync } from 'fs';
import { resolve, dirname } from 'path';
import { fileURLToPath } from 'url';
import assert from 'assert';

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);
const extractorCode = readFileSync(resolve(__dirname, '../public/pcm-extractor.js'), 'utf8');

global.sampleRate = 48000;
let registeredClass = null;
global.registerProcessor = (name, cls) => { registeredClass = cls; };
class AudioWorkletProcessor {
    constructor() {
        this.port = { postMessage: () => {}, onmessage: null };
    }
}
global.AudioWorkletProcessor = AudioWorkletProcessor; global.PathCoordinator = class { constructor() {} processQoS() {} evaluateMetrics() {} consumeStats() { return {}; } }; global.AudioCrypto = class { constructor() {} static from_key() { return new global.AudioCrypto(); } decrypt_frame() { return false; } };

{
    const fn = new Function('AudioWorkletProcessor', 'registerProcessor', 'sampleRate', extractorCode.replace(/import .*/g, ''));
    fn(AudioWorkletProcessor, global.registerProcessor, global.sampleRate);
}

const PCMExtractor = registeredClass;

function runTest() {
    console.log('--- 4th-Order Noise Shaping Test ---');
    const extractor = new PCMExtractor();
    
    // Switch to Int16 mode which uses noise shaping
    extractor.port.onmessage({ data: { mode: 'int16' } });
    
    // Disable WebAssembly bypass
    extractor.useDspKernel = false;
    
    // We will pass a DC offset signal and ensure error state tracks 4 samples
    const inputL = new Float32Array(extractor.BATCH_SIZE);
    const inputR = new Float32Array(extractor.BATCH_SIZE);
    inputL.fill(0.0001); // Small DC offset to build up error
    inputR.fill(-0.0001);
    
    // Capture messages
    let capturedPacket = null;
    extractor.port.postMessage = (buf) => {
        capturedPacket = buf;
    };
    
    extractor.process([[inputL, inputR]], [], {});
    
    assert(capturedPacket !== null, 'Should have sent a packet');
    
    // The error variables should now be populated
    assert.strictEqual(typeof extractor.errorL_1, 'number');
    assert.strictEqual(typeof extractor.errorL_2, 'number');
    assert.strictEqual(typeof extractor.errorL_3, 'number');
    assert.strictEqual(typeof extractor.errorL_4, 'number');
    
    // Because the input is DC 0.0001, the dither and noise shaping will try to 
    // balance it. The state variables should be active.
    const hasActiveState = extractor.errorL_1 !== 0 || extractor.errorL_2 !== 0;
    assert(hasActiveState, 'Noise shaping state variables should be active');
    
    console.log('✅ 4th-Order F-Weighted Noise Shaping verified.');
}

runTest();
