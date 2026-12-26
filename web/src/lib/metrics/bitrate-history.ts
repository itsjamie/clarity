export const BITRATE_HISTORY_WINDOW_MS = 30_000;
export const BITRATE_SAMPLE_INTERVAL_MS = 1_000;

export interface BitrateSample {
  bitrate: number;
  sampledAt: number;
}

/** Adds what the rate is now. Nothing counts before the first one is known. After that, one that is
 * not known is none. */
export function appendBitrateSample(
  history: readonly BitrateSample[],
  bitrate: number | undefined,
  sampledAt: number,
): readonly BitrateSample[] {
  if (bitrate === undefined && history.length === 0) return history;
  const cutoff = sampledAt - BITRATE_HISTORY_WINDOW_MS;
  const usable = Number.isFinite(bitrate) ? Math.max(0, bitrate!) : 0;
  return [...history.filter((entry) => entry.sampledAt >= cutoff), { bitrate: usable, sampledAt }];
}

export function bitratePeak(samples: readonly BitrateSample[]): number {
  return samples.reduce((peak, sample) => Math.max(peak, sample.bitrate), 0);
}

export function bitrateChartCeiling(peak: number): number {
  const minimumCeiling = 1_000_000;
  if (!Number.isFinite(peak) || peak <= minimumCeiling) return minimumCeiling;

  const magnitude = 10 ** Math.floor(Math.log10(peak));
  const normalized = peak / magnitude;
  const rounded = normalized <= 1 ? 1 : normalized <= 2 ? 2 : normalized <= 5 ? 5 : 10;
  return rounded * magnitude;
}
