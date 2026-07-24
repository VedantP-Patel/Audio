export interface ExtractorConfig {
  sampleRate: number;
  channels: number;
  targetBitDepth: 16 | 24 | 32;
}

export class PcmExtractorController {
  private config: ExtractorConfig;

  constructor(config: ExtractorConfig) {
    this.config = config;
  }

  public getConfig(): ExtractorConfig {
    return { ...this.config };
  }
}
