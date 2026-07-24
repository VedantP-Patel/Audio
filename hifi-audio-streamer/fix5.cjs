const fs = require('fs');
let p2 = fs.readFileSync('src/audio/PCMPlayerWorklet.ts', 'utf8');
p2 = p2.replace(/\+ 4n/g, '+ 4');
p2 = p2.replace(/- 4n/g, '- 4');
p2 = p2.replace(/>>> 0n/g, '>>> 0');
p2 = p2.replace(/\+= 1n/g, '+= 1');
p2 = p2.replace(/\+= 2n/g, '+= 2');
p2 = p2.replace(/\+= 4n/g, '+= 4');
p2 = p2.replace(/\+= 8n/g, '+= 8');
// Fix ArrayBufferLike error
p2 = p2.replace(/new Uint8Array\(this.sharedBuffer\)/g, 'new Uint8Array(this.sharedBuffer as any)');
fs.writeFileSync('src/audio/PCMPlayerWorklet.ts', p2);

let p1 = fs.readFileSync('src/audio/PCMExtractorWorklet.ts', 'utf8');
p1 = p1.replace(/new Uint8Array\(this.sharedBuffer\)/g, 'new Uint8Array(this.sharedBuffer as any)');
fs.writeFileSync('src/audio/PCMExtractorWorklet.ts', p1);
