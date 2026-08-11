export function normalizeWorkletMessage(data) {
  if (!data || typeof data !== 'object') return data;

  if (data.type && typeof data.type === 'string') {
    return data;
  }

  if (data.command === 'init-dsp-kernel') {
    return { type: 'init-dsp-kernel', wasmBytes: data.wasmBytes };
  }

  if (data.command === 'set-e2ee-key') {
    return { type: 'set-e2ee-key', key: data.key };
  }

  if (data.command === 'set-profile') {
    return { type: 'set-profile', profile: data.profile, targetMs: data.targetMs, key: data.key };
  }

  if (data.command === 'reset') {
    return { type: 'reset' };
  }

  if (data.command === 'reset-sequence') {
    return { type: 'reset-sequence' };
  }

  if (data.command === 'set-room-sync-offset') {
    return { type: 'set-room-sync-offset', offsetMs: data.offsetMs };
  }

  if (data.command === 'set-clock-offset') {
    return { type: 'set-clock-offset', offsetMs: data.offsetMs, rttMs: data.rttMs };
  }

  if (data.command === 'set-gain') {
    return { type: 'set-gain', gain: data.gain };
  }

  if (data.buffer !== undefined) {
    return { type: 'ab', ab: data.buffer };
  }

  return data;
}
