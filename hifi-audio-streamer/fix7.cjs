const fs = require('fs');
let p2 = fs.readFileSync('src/audio/PCMPlayerWorklet.ts', 'utf8');
// To fix BigInt to number math, we just append 'n' to the literal numbers and convert the other operand to BigInt, or convert the BigInt to Number.
// Let's just find the offending lines and convert the BigInt to Number.
// But we don't know exactly which variables are BigInt.
// Actually, 	his.dspKernel.alloc returns a number. 	his.dspKernel.process takes numbers.
// There is NO BigInt natively in WebAssembly unless explicitly returning i64.
// Let's check where the BigInt is coming from!
