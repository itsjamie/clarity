import {
  ADAPTATION_POLICY,
  type AdaptationDecision,
  type QualityAdaptationController,
} from '@/lib/webrtc/quality-adaptation';

/**
 * Whether the connection to one viewer holds their picture back. The host reads
 * "Weak connection" beside their name in every state but `good`.
 *
 *   good(n) --MEASURED(limited)-->             good(n+1), slow from the third in a row
 *   good, slow --MEASURED(not limited)-->      good(0)
 *   any     --MEASURED(limited, went down)-->  lowered
 *   any     --MEASURED(cpu, went down)-->      good(0)
 *   lowered --MEASURED | RESTARTED (best)-->   as from good(0)
 *   lowered --anything else-->                 lowered
 *   good, slow --RESTARTED-->                  good(0)
 *
 * A measurement is limited when `bandwidth` or `network` holds the picture back.
 * `best` says that the viewer's level is the best there is.
 *
 * Invariants: one or two limited measurements say nothing, because every share
 * starts slowly. `cpu` never counts: that is this computer, not the connection.
 * No state is final.
 */
export type ConnectionStrength =
  /** `limited` measurements in a row were limited, fewer than three. */
  | { kind: 'good'; limited: number }
  /** Three or more in a row were, and the level stayed. */
  | { kind: 'slow' }
  /** It cost a level that is still missing. */
  | { kind: 'lowered' };

export type StrengthEvent =
  /** What the quality adaptation made of one measurement. */
  | ({ type: 'MEASURED'; best: boolean } & Pick<AdaptationDecision, 'changed' | 'limitation'>)
  /** Another picture or strategy, so the measurements start over. */
  | { type: 'RESTARTED'; best: boolean };

export const GOOD_CONNECTION: ConnectionStrength = { kind: 'good', limited: 0 };

export function strengthTransition(state: ConnectionStrength, event: StrengthEvent): ConnectionStrength {
  const from = state.kind === 'lowered' && event.best ? GOOD_CONNECTION : state;
  if (event.type === 'RESTARTED') return from.kind === 'lowered' ? from : GOOD_CONNECTION;
  const limited = event.limitation === 'bandwidth' || event.limitation === 'network';
  if (event.changed && event.limitation !== 'none') return limited ? { kind: 'lowered' } : GOOD_CONNECTION;
  if (from.kind === 'lowered') return from;
  if (!limited) return GOOD_CONNECTION;
  if (from.kind === 'slow' || from.limited + 1 >= ADAPTATION_POLICY.unhealthySamplesToDegrade) return { kind: 'slow' };
  return { kind: 'good', limited: from.limited + 1 };
}

export function isWeak(strength: ConnectionStrength): boolean {
  return strength.kind !== 'good';
}

/** Whether a viewer's level is the best, also while their data saver shows the lowest over it. */
export function atBestLevel(adaptation: QualityAdaptationController): boolean {
  const own = adaptation.clone();
  own.videoLimit = 'normal';
  return own.profile.level === 'high';
}
