import type { StageSignal } from '@/generated/protocol';

export type Marker = Extract<StageSignal, { kind: 'marker' }>;

/** Disabled ignores points. Enabled accepts a named point for two seconds.
 * Nearby samples form a bounded trail. Expiration only clears its own marker.
 * Toggling or replacing the source clears the entire stroke. */
export type PointerState =
  | { kind: 'disabled' }
  | { kind: 'enabled' }
  | { kind: 'visible'; marker: Marker; since: number; trail: readonly Marker[] };

type Event = { kind: 'toggle' } | { kind: 'clear' } | { kind: 'expire'; marker: Marker }
  | { kind: 'point'; marker: Marker; now: number };

export function transitionPointer(state: PointerState, event: Event): PointerState {
  if (event.kind === 'toggle') return { kind: state.kind === 'disabled' ? 'enabled' : 'disabled' };
  if (state.kind === 'disabled') return state;
  if (event.kind === 'point') {
    if (state.kind === 'visible' && event.now - state.since < 60) return state;
    const trail = state.kind === 'visible' && event.now - state.since < 300
      && state.marker.name === event.marker.name ? state.trail.slice(-31) : [];
    return { kind: 'visible', marker: event.marker, since: event.now, trail: [...trail, event.marker] };
  }
  if (event.kind === 'clear' || (state.kind === 'visible' && state.marker === event.marker)) {
    return { kind: 'enabled' };
  }
  return state;
}
