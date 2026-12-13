import type { StageSignal } from '@/generated/protocol';

export type Marker = Extract<StageSignal, { kind: 'marker' }>;

/** Disabled ignores points. Enabled accepts a named point for two seconds.
 * Expiration only clears its own marker. Toggling or replacing the source clears it. */
export type PointerState =
  | { kind: 'disabled' }
  | { kind: 'enabled' }
  | { kind: 'visible'; marker: Marker; since: number };

type Event = { kind: 'toggle' } | { kind: 'clear' } | { kind: 'expire'; marker: Marker }
  | { kind: 'point'; marker: Marker; now: number };

export function transitionPointer(state: PointerState, event: Event): PointerState {
  if (event.kind === 'toggle') return { kind: state.kind === 'disabled' ? 'enabled' : 'disabled' };
  if (state.kind === 'disabled') return state;
  if (event.kind === 'point') {
    if (state.kind === 'visible' && event.now - state.since < 250) return state;
    return { kind: 'visible', marker: event.marker, since: event.now };
  }
  if (event.kind === 'clear' || (state.kind === 'visible' && state.marker === event.marker)) {
    return { kind: 'enabled' };
  }
  return state;
}
