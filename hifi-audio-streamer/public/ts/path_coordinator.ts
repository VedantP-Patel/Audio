export type QoSProfileTier = 1 | 2 | 3;

export interface TelemetryReport {
  rttMs: number;
  jitterMs: number;
  packetLossRatio: number;
}

export class PathCoordinatorController {
  private currentTier: QoSProfileTier = 1;

  public updateTelemetry(report: TelemetryReport): QoSProfileTier {
    if (report.packetLossRatio > 0.05 || report.rttMs > 80) {
      this.currentTier = 3;
    } else if (report.packetLossRatio > 0.01 || report.rttMs > 35) {
      this.currentTier = 2;
    } else {
      this.currentTier = 1;
    }
    return this.currentTier;
  }

  public getCurrentTier(): QoSProfileTier {
    return this.currentTier;
  }
}
