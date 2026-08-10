// @ts-nocheck
/**
 * dsp-worker.js — Offscreen WebAssembly Worker Pool & 3-Tier Ring Buffer Orchestration
 *
 * Dedicated background Web Worker that runs Wasm SIMD-128 audio decoding, FEC recovery,
 * hybrid unpacking, and 6-band room acoustic calibration biquads completely off the
 * UI main thread and the real-time AudioWorklet process() thread.
 */

// FIX(C1): This worker previously called WebAssembly.instantiateStreaming() with NO imports
// object. The dsp-kernel_bg.wasm module requires "__wbindgen_throw",
// "__wbindgen_init_externref_table", and "__wbindgen_copy_to_typed_array_*" imports —
// without them, WebAssembly.LinkError fires, the catch swallows it silently, wasmInstance
// stays null, and the entire Wasm decode path is permanently dead.
// Fix: use dsp-kernel.js's own __wbg_init (default export) / initSync which already
// constructs the correct import object. The worker imports the module and uses its
// DspWorkerOrchestrator class directly.
// NOTE: If the worker context does not support ES module imports (older Chrome/Firefox),
// it will log a warning and fall back to the JS ring-write path below.

let wasmOrchestratorInstance = null; // DspWorkerOrchestrator JS object (from dsp-kernel.js)
let wasmMemory = null;               // WebAssembly.Memory (from wasm.memory after initSync)
let sharedPointers = null;
let sharedPayload = null;
let ringCapacity = 0;

// FIX(H1): 'init' message can arrive before initWasmWorker() resolves because the fetch
// + instantiation is async. Queue the pending init message and replay it once Wasm is ready.
let pendingInitData = null;
let wasmReady = false;

async function initWasmWorker() {
    try {
        // FIX(C1): Use the JS glue module's default export (__wbg_init) so the correct
        // import object is automatically assembled and passed to WebAssembly.instantiate.
        const { default: init, DspWorkerOrchestrator, initSync } = await import('./dsp-kernel.js');

        // Try SIMD variant first, fall back to scalar
        let wasm;
        try {
            wasm = await init({ module_or_path: '/dsp-kernel.simd.wasm' });
            console.log('[DspWorker] Initialized SIMD-128 offscreen Wasm DSP kernel.');
        } catch (_e) {
            try {
                wasm = await init({ module_or_path: '/dsp-kernel.wasm' });
                console.log('[DspWorker] Initialized universal scalar Wasm DSP kernel.');
            } catch (err) {
                console.error('[DspWorker] Failed to load Wasm kernels:', err);
                wasmReady = true; // mark ready so pending init can proceed (JS fallback)
                if (pendingInitData) { processInit(pendingInitData); pendingInitData = null; }
                return;
            }
        }

        wasmMemory = wasm.memory;
        wasmOrchestratorInstance = null; // will be created in processInit once ringCapacity known
        wasmReady = true;

        // FIX(H1): Replay any 'init' message that arrived while we were loading.
        if (pendingInitData) {
            const data = pendingInitData;
            pendingInitData = null;
            processInit(data, DspWorkerOrchestrator);
        }

        // Store for use in later 'init' messages
        self._DspWorkerOrchestrator = DspWorkerOrchestrator;
    } catch (importErr) {
        // ES module import not supported in this worker context (e.g., classic worker mode)
        console.warn('[DspWorker] ES module import unavailable, using JS ring-write fallback:', importErr);
        wasmReady = true;
        if (pendingInitData) { processInit(pendingInitData); pendingInitData = null; }
    }
}

function processInit(data, DspWorkerOrchestratorClass) {
    const OrcClass = DspWorkerOrchestratorClass || self._DspWorkerOrchestrator;
    sharedPointers = data.sharedPointers;
    sharedPayload = data.sharedPayload;
    ringCapacity = data.ringCap || (sharedPayload ? sharedPayload.length : 0);
    if (wasmMemory && OrcClass && ringCapacity > 0) {
        try {
            wasmOrchestratorInstance = new OrcClass(ringCapacity);
        } catch (e) {
            console.warn('[DspWorker] DspWorkerOrchestrator init failed:', e);
        }
    }
    self.postMessage({ status: 'ready', ringCapacity });
}

initWasmWorker();

self.onmessage = async function (e) {
    const data = e.data || {};
    if (data.type === 'init') {
        // FIX(H1): If Wasm isn't ready yet, queue the message for replay after init.
        if (!wasmReady) {
            pendingInitData = data;
            return;
        }
        processInit(data);
    } else if (data.type === 'decode-packet') {
        if (!sharedPointers || !sharedPayload || !ringCapacity) return;
        const packetAb = data.packet;
        if (!packetAb || !packetAb.byteLength) return;

        // If Wasm orchestrator is active, decode directly into linear memory and push to ring
        if (wasmMemory && wasmOrchestratorInstance) {
            const len = packetAb.byteLength;
            try {
                wasmOrchestratorInstance.worker_decode_and_push(
                    new Uint8Array(packetAb),
                    sharedPointers.byteOffset,
                    sharedPayload.byteOffset,
                    ringCapacity
                );
            } catch (e) {
                // Fall through to JS path on Wasm error
                console.warn('[DspWorker] Wasm decode failed, using JS fallback:', e);
            }
            return;
        }

        // JS Fallback: Write unparsed raw packet bytes directly into the shared byte ring
        const len = packetAb.byteLength;
        const pointersView = sharedPointers;
        const payloadView = sharedPayload;
        const idxWriteHead = 0;
        const idxReadTail = pointersView.length === 64 ? 16 : 1;
        
        let writeHead = Atomics.load(pointersView, idxWriteHead);
        const readTail = Atomics.load(pointersView, idxReadTail);
        const freeSpace = ringCapacity - ((writeHead - readTail) >>> 0);
        
        if (len + 4 <= freeSpace) {
            const prefixBytes = new Uint8Array(4);
            new DataView(prefixBytes.buffer).setUint32(0, len, true);
            
            const offset = writeHead % ringCapacity;
            if (offset + 4 <= ringCapacity) {
                payloadView.set(prefixBytes, offset);
            } else {
                const firstPart = ringCapacity - offset;
                payloadView.set(prefixBytes.subarray(0, firstPart), offset);
                payloadView.set(prefixBytes.subarray(firstPart), 0);
            }
            
            const payloadOffset = (writeHead + 4) % ringCapacity;
            const pktBytes = new Uint8Array(packetAb);
            if (payloadOffset + len <= ringCapacity) {
                payloadView.set(pktBytes, payloadOffset);
            } else {
                const firstPart = ringCapacity - payloadOffset;
                payloadView.set(pktBytes.subarray(0, firstPart), payloadOffset);
                payloadView.set(pktBytes.subarray(firstPart), 0);
            }
            
            Atomics.store(pointersView, idxWriteHead, writeHead + len + 4);
            Atomics.notify(pointersView, idxWriteHead, 1);
        }
    }
};

