const fs = require('fs');

let p1 = fs.readFileSync('src/audio/PCMExtractorWorklet.ts', 'utf8');
p1 = p1.replace('dspLoudness: boolean', 'dspLoudness: EbuR128LoudnessMeter | null');
p1 = p1.replace('_explicitMode: string | null', '_explicitMode: any');
p1 = p1.replace('denoiseEnabled: boolean', 'denoiseEnabled: any');
p1 = p1.replace(/Uint8Array<ArrayBufferLike>/g, 'Uint8Array');
p1 = p1.replace(/ArrayBufferLike/g, 'ArrayBuffer');
fs.writeFileSync('src/audio/PCMExtractorWorklet.ts', p1);

let p2 = fs.readFileSync('src/audio/PCMPlayerWorklet.ts', 'utf8');
// Fix duplicate property list: remove the second block of properties
// We look for 'packetQueue: any[];' in the second block and delete it.
p2 = p2.replace(/    sampleRateVal: number; scale: number; BUFFER_SIZE.*ringBuffer: RingBuffer \| null;/s, '');
// Fix BigInt arithmetic (add 'n' to numbers where a BigInt is used)
p2 = p2.replace(/\+ 4/g, '+ 4n');
p2 = p2.replace(/- 4/g, '- 4n');
p2 = p2.replace(/>>> 0/g, '>>> 0n');
p2 = p2.replace(/\+= 1/g, '+= 1n');
p2 = p2.replace(/\+= 2/g, '+= 2n');
p2 = p2.replace(/\+= 4/g, '+= 4n');
p2 = p2.replace(/\+= 8/g, '+= 8n');
p2 = p2.replace(/Uint8Array<ArrayBufferLike>/g, 'Uint8Array');
p2 = p2.replace(/ArrayBufferLike/g, 'ArrayBuffer');
p2 = p2.replace(/Uint16Array<ArrayBufferLike>/g, 'Uint16Array');
fs.writeFileSync('src/audio/PCMPlayerWorklet.ts', p2);
