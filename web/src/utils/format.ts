export function formatBitrate(bitsPerSecond: number): string {
  if (bitsPerSecond >= 1_000_000) return `${(bitsPerSecond / 1_000_000).toFixed(1)} Mbps`;
  if (bitsPerSecond >= 1_000) return `${(bitsPerSecond / 1_000).toFixed(0)} Kbps`;
  return `${bitsPerSecond.toFixed(0)} bps`;
}

export function formatResolution(width: number, height: number): string {
  return `${width} × ${height}`;
}

export function formatPercent(ratio: number): string {
  return `${(ratio * 100).toFixed(1)}%`;
}

export function formatRemaining(isoTimestamp: string, now = Date.now()): string {
  const milliseconds = Math.max(0, Date.parse(isoTimestamp) - now);
  const hours = Math.floor(milliseconds / 3_600_000);
  const minutes = Math.floor((milliseconds % 3_600_000) / 60_000);
  return hours > 0 ? `${hours}h ${minutes}m` : `${minutes}m`;
}

/** A short time in a sentence, such as "5 minutes" or "48 seconds". It is never nothing. */
export function timeInWords(milliseconds: number): string {
  const seconds = Math.max(1, Math.ceil(milliseconds / 1_000));
  if (seconds >= 120) return Math.round(seconds / 60) + ' minutes';
  return seconds === 1 ? '1 second' : seconds + ' seconds';
}
