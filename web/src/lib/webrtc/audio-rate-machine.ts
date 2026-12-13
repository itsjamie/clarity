/** Each peer starts full. Six seconds of transport pressure while video
 * is at its lowest profile allow reduced audio. Restore full audio before
 * any video upgrade. No terminal state. Discard with the peer or source. */
export type AudioRate =
  | { kind: 'full' }
  | { kind: 'timing'; since: number }
  | { kind: 'reduced' };

export function audioRateTransition(
  state: AudioRate,
  atFloor: boolean,
  availableBps: number | undefined,
  now: number,
): AudioRate {
  // The same 600 kbps emergency video budget as the native sender.
  if (!atFloor || availableBps === undefined || availableBps >= 728_000) return { kind: 'full' };
  if (state.kind === 'reduced') return state;
  if (availableBps >= 712_000) return { kind: 'full' };
  if (state.kind === 'full') return { kind: 'timing', since: now };
  return now - state.since >= 6_000 ? { kind: 'reduced' } : state;
}

export function audioLimit(rate: AudioRate): number {
  return rate.kind === 'reduced' ? 64_000 : 128_000;
}
