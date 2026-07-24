export interface AudioChunkPayload {
  chunk: ArrayBuffer | Float32Array;
  sampleRate: number;
  channels: number;
  bitDepth: number;
  sequence: number;
}

export interface PlayerCommandMessage {
  command: string;
  enabled?: boolean;
  offsetMs?: number;
  wasmBytes?: ArrayBuffer;
  key?: string;
  tapsL?: number[];
  tapsR?: number[];
}

export class PcmPlayerController {
  private sampleRate: number;
  private bufferSize: number;
  private roomSyncOffsetMs: number = 0;

  constructor(sampleRate: number = 48000, bufferSize: number = 4096) {
    this.sampleRate = sampleRate;
    this.bufferSize = bufferSize;
  }

  public setRoomSyncOffset(offsetMs: number): void {
    this.roomSyncOffsetMs = Math.max(-50, Math.min(50, offsetMs));
  }

  public getRoomSyncOffset(): number {
    return this.roomSyncOffsetMs;
  }
}
