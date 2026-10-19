// The AudioWorklet global scope is not part of `lib.dom`, so the three names a
// processor is built from — `AudioWorkletProcessor`, `registerProcessor` and
// `sampleRate` — are unresolvable in a plain TS project. `pcm-player.ts` carried
// `// @ts-nocheck` to silence them, which switched off type checking on the most
// timing-critical file in the browser path: a typo in a hot-path field name was
// a silent runtime `undefined` rather than a build error.
//
// This is the minimum surface those files actually use. `@types/audioworklet` is
// the fuller alternative, but it declares the whole `AudioWorkletGlobalScope`
// and conflicts with `lib: ["DOM"]` in `tsconfig.json`, which this does not.

declare class AudioWorkletProcessor {
  readonly port: MessagePort;
  constructor(options?: unknown);
  process(
    inputs: Float32Array[][],
    outputs: Float32Array[][],
    parameters: Record<string, Float32Array>,
  ): boolean;
}

declare function registerProcessor(
  name: string,
  processorCtor: new (options?: unknown) => AudioWorkletProcessor,
): void;

/** Sample rate of the `BaseAudioContext` this worklet is running in. */
declare const sampleRate: number;

/** Current time in the audio context, in seconds. */
declare const currentTime: number;

/** Number of frames processed since the context started. */
declare const currentFrame: number;
