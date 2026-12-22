// Nine microphone inputs, display audio, then the calibration oscillator.
// Unobserved audio must never be counted as a gap-free interval.
export function gapReading({ elapsed, gaps }: { elapsed: number; gaps: number[] }) {
  const meterMs = Math.round(elapsed * 1000);
  const referenceGapMs = gaps[10];
  if (!Number.isFinite(elapsed) || elapsed < 1.8 || referenceGapMs !== 0 ||
      gaps.length !== 11 || gaps.some(gap => !Number.isFinite(gap) || gap < 0)) {
    return { meterMs, referenceGapMs, micGapMs: null, displayGapMs: null };
  }
  return { meterMs, referenceGapMs, micGapMs: Math.max(...gaps.slice(0, 9)), displayGapMs: gaps[9] };
}

// Use the worst incoming track, so eight healthy microphones cannot
// dilute a ninth speaker's loss. Inputs are deltas over the same interval.
export function worstConcealment(rows: { samples: number; concealed: number }[]) {
  if (!rows.length || rows.some(({ samples, concealed }) =>
    !Number.isFinite(samples) || !Number.isFinite(concealed) ||
    samples <= 0 || concealed < 0 || concealed > samples)) {
    throw new Error('Invalid microphone sample counters');
  }
  const fraction = Math.max(...rows.map(row => row.concealed / row.samples));
  return { percent: Math.round(fraction * 1000) / 10, excessive: fraction >= 0.1 };
}
