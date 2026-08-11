import assert from 'node:assert/strict';
import { normalizeWorkletMessage } from '../src/audio-worklets/worklet-message-protocol.js';

const initMessage = normalizeWorkletMessage({ command: 'init-dsp-kernel', wasmBytes: [1, 2, 3] });
assert.equal(initMessage.type, 'init-dsp-kernel');
assert.deepEqual(initMessage.wasmBytes, [1, 2, 3]);

const packetMessage = normalizeWorkletMessage({ buffer: new Uint8Array([4, 5, 6]) });
assert.equal(packetMessage.type, 'ab');
assert.deepEqual(Array.from(packetMessage.ab), [4, 5, 6]);

const sharedBufferMessage = normalizeWorkletMessage({ type: 'INIT_SHARED_BUFFER', sharedBuffer: new SharedArrayBuffer(16) });
assert.equal(sharedBufferMessage.type, 'INIT_SHARED_BUFFER');
assert.equal(sharedBufferMessage.sharedBuffer.byteLength, 16);

console.log('receiver worklet protocol checks passed');
