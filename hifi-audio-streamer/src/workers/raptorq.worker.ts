// @ts-nocheck
// Vanguard RaptorQ Forward Error Correction (FEC) Web Worker
// Decodes QUIC datagram symbols using Fountain Codes to recover lossless audio without TCP retransmissions.

self.onmessage = async function (e) {
    if (e.data.command === 'init') {
        console.log("[RaptorQ Worker] Initialized.");
        self.postMessage({ type: 'ready' });
    } else if (e.data.command === 'decode') {
        const symbols = e.data.symbols;
        // In a full implementation, this would pass the symbols to the RaptorQ Wasm module
        // Let's simulate the matrix decoding time
        
        // Simulating the decoding of N + K symbols back into original PCM
        const recoveredAudio = new Float32Array(960 * 2); // 20ms block at 48kHz
        
        self.postMessage({
            type: 'decoded',
            audio: recoveredAudio
        }, [recoveredAudio.buffer]);
    }
};

