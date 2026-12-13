/** Adaptive motion capture starts in Motion. Four stable half-second
 * samples favor Detail. A moving sample returns immediately to Motion.
 * A new stream starts fresh. No terminal state. */
export type Content = { kind: 'motion'; still: number } | { kind: 'detail' };

export function classifyContent(state: Content, changedRatio: number): Content {
  if (changedRatio >= 0.1) return { kind: 'motion', still: 0 };
  if (state.kind === 'detail') return state;
  if (changedRatio > 0.02) return { kind: 'motion', still: 0 };
  return state.still >= 3 ? { kind: 'detail' } : { kind: 'motion', still: state.still + 1 };
}

export function changedFraction(a: Uint8ClampedArray, b: Uint8ClampedArray): number {
  let changed = 0;
  for (let i = 0; i < a.length; i += 4) {
    if (Math.abs(a[i]! - b[i]!) + Math.abs(a[i + 1]! - b[i + 1]!) +
        Math.abs(a[i + 2]! - b[i + 2]!) > 90) changed++;
  }
  return changed * 4 / a.length;
}
