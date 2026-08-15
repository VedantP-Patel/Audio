/* tslint:disable */
/* eslint-disable */

export class BroadcasterEngine {
    free(): void;
    [Symbol.dispose](): void;
    constructor(room_pin: string);
    send_audio_packet(packet: Uint8Array): void;
    start_broadcast(): void;
    stop_broadcast(): void;
}

export function main(): void;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_broadcasterengine_free: (a: number, b: number) => void;
    readonly broadcasterengine_new: (a: number, b: number) => [number, number, number];
    readonly broadcasterengine_send_audio_packet: (a: number, b: number, c: number) => void;
    readonly broadcasterengine_start_broadcast: (a: number) => [number, number];
    readonly broadcasterengine_stop_broadcast: (a: number) => void;
    readonly main: () => void;
    readonly wasm_bindgen_c2a4797aea51b1d1___convert__closures_____invoke_______true_: (a: number, b: number) => void;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_exn_store: (a: number) => void;
    readonly __externref_table_alloc: () => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_destroy_closure: (a: number, b: number) => void;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
