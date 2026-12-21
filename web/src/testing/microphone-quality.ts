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
