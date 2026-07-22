/**
 * dsp-worker.js — Offscreen WebAssembly Worker Pool & 3-Tier Ring Buffer Orchestration
 *
 * Dedicated background Web Worker that runs Wasm SIMD-128 audio decoding, FEC recovery,
 * hybrid unpacking, and 6-band room acoustic calibration biquads completely off the
 * UI main thread and the real-time AudioWorklet process() thread.
 */

let wasmInstance = null;
let wasmMemory = null;
let workerOrchestrator = null;
let sharedPointers = null;
let sharedPayload = null;
let ringCapacity = 0;

async function initWasmWorker() {
    try {
        const wasmResponse = await fetch('/dsp-kernel.simd.wasm');
        if (wasmResponse.ok) {
            const result = await WebAssembly.instantiateStreaming(wasmResponse);
            wasmInstance = result.instance.exports;
            wasmMemory = wasmInstance.memory;
            console.log('[DspWorker] Initialized SIMD-128 offscreen Wasm DSP kernel.');
        } else {
            throw new Error('SIMD fetch failed');
        }
    } catch (e) {
        try {
            const fallbackResponse = await fetch('/dsp-kernel.wasm');
            const result = await WebAssembly.instantiateStreaming(fallbackResponse);
            wasmInstance = result.instance.exports;
            wasmMemory = wasmInstance.memory;
            console.log('[DspWorker] Initialized universal scalar Wasm DSP kernel.');
        } catch (err) {
            console.error('[DspWorker] Failed to load Wasm kernels:', err);
        }
    }
}

initWasmWorker();

self.onmessage = async function (e) {
    const data = e.data || {};
    if (data.type === 'init') {
        sharedPointers = data.sharedPointers;
        sharedPayload = data.sharedPayload;
        ringCapacity = data.ringCap || (sharedPayload ? sharedPayload.length / 2 : 0);
        if (wasmInstance && wasmInstance.DspWorkerOrchestrator_new) {
            workerOrchestrator = wasmInstance.DspWorkerOrchestrator_new(ringCapacity);
        }
        self.postMessage({ status: 'ready', ringCapacity });
    } else if (data.type === 'decode-packet') {
        if (!sharedPointers || !sharedPayload || !ringCapacity) return;
        const packetAb = data.packet;
        if (!packetAb || !packetAb.byteLength) return;

        // If Wasm orchestrator is active, decode directly into linear memory and push to ring
        if (wasmInstance && workerOrchestrator && wasmMemory) {
            const len = packetAb.byteLength;
            let pktPtr = 0;
            if (wasmInstance.dsp_kernel_malloc) {
                pktPtr = wasmInstance.dsp_kernel_malloc(len);
            }
            if (pktPtr && wasmMemory.buffer) {
                const wasmBytes = new Uint8Array(wasmMemory.buffer, pktPtr, len);
                wasmBytes.set(new Uint8Array(packetAb));
                wasmInstance.DspWorkerOrchestrator_worker_decode_and_push(
                    workerOrchestrator,
                    pktPtr,
                    len,
                    sharedPointers.byteOffset,
                    sharedPayload.byteOffset,
                    ringCapacity
                );
                if (wasmInstance.dsp_kernel_free) {
                    wasmInstance.dsp_kernel_free(pktPtr, len);
                }
                return;
            }
        }

        // JS Fallback decoding if Wasm orchestrator allocation is pending
        const headerView = new Uint8Array(packetAb);
        const formatTag = headerView[0] & 0x1F;
        const hasPtp = (headerView[0] & 0x20) !== 0;
        const headerLen = hasPtp ? 16 : 8;
        if (packetAb.byteLength <= headerLen) return;

        const payloadBytes = new Uint8Array(packetAb, headerLen);
        const pointersView = sharedPointers;
        const payloadView = sharedPayload;
        let writeHead = Atomics.load(pointersView, 0);
        const readTail = Atomics.load(pointersView, 4); // Index 4 (16 bytes alignas 64)

        if (formatTag === 1) {
            const frameCount = Math.floor(payloadBytes.length / 8);
            for (let i = 0; i < frameCount; i++) {
                const nextWrite = (writeHead + 1) % ringCapacity;
                if (nextWrite === readTail) break;
                const lBits = (payloadBytes[i * 8] | (payloadBytes[i * 8 + 1] << 8) | (payloadBytes[i * 8 + 2] << 16) | (payloadBytes[i * 8 + 3] << 24)) >>> 0;
                const rBits = (payloadBytes[i * 8 + 4] | (payloadBytes[i * 8 + 5] << 8) | (payloadBytes[i * 8 + 6] << 16) | (payloadBytes[i * 8 + 7] << 24)) >>> 0;
                const lBuf = new Float32Array(new Uint32Array([lBits]).buffer)[0];
                const rBuf = new Float32Array(new Uint32Array([rBits]).buffer)[0];
                payloadView[writeHead * 2] = lBuf;
                payloadView[writeHead * 2 + 1] = rBuf;
                writeHead = nextWrite;
            }
        } else if (formatTag === 4) {
            const frameCount = Math.floor(payloadBytes.length / 6);
            for (let i = 0; i < frameCount; i++) {
                const nextWrite = (writeHead + 1) % ringCapacity;
                if (nextWrite === readTail) break;
                let lRaw = (payloadBytes[i * 6] | (payloadBytes[i * 6 + 1] << 8) | (payloadBytes[i * 6 + 2] << 16));
                if (lRaw & 0x800000) lRaw |= ~0xFFFFFF;
                let rRaw = (payloadBytes[i * 6 + 3] | (payloadBytes[i * 6 + 4] << 8) | (payloadBytes[i * 6 + 5] << 16));
                if (rRaw & 0x800000) rRaw |= ~0xFFFFFF;
                payloadView[writeHead * 2] = lRaw / 8388608.0;
                payloadView[writeHead * 2 + 1] = rRaw / 8388608.0;
                writeHead = nextWrite;
            }
        } else {
            const frameCount = Math.floor(payloadBytes.length / 4);
            const intView = new Int16Array(packetAb, headerLen, frameCount * 2);
            for (let i = 0; i < frameCount; i++) {
                const nextWrite = (writeHead + 1) % ringCapacity;
                if (nextWrite === readTail) break;
                payloadView[writeHead * 2] = intView[i * 2] / 32768.0;
                payloadView[writeHead * 2 + 1] = intView[i * 2 + 1] / 32768.0;
                writeHead = nextWrite;
            }
        }
        Atomics.store(pointersView, 0, writeHead);
    }
};
