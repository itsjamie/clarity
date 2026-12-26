/**
 * Idle has no engine. Start enters loading while the voice code downloads,
 * and again retires whatever ran before. Only the matching ticket can mount
 * its engine and enter active. Updates replace the snapshot of that engine
 * alone. Stop returns to idle from any state. There is no terminal state.
 * Mounts and updates from a retired ticket or engine change nothing.
 */
export type MediaState<E, S> =
  | { kind: 'idle' }
  | { kind: 'loading'; ticket: symbol }
  | { kind: 'active'; ticket: symbol; current: { engine: E; snapshot: S } };

type MediaEvent<E, S> =
  | { kind: 'start'; ticket: symbol }
  | { kind: 'mount'; ticket: symbol; engine: E; snapshot: S }
  | { kind: 'update'; engine: E; snapshot: S }
  | { kind: 'stop' };

export function mediaTransition<E, S>(state: MediaState<E, S>, event: MediaEvent<E, S>): MediaState<E, S> {
  switch (event.kind) {
    case 'start': return { kind: 'loading', ticket: event.ticket };
    case 'mount': return state.kind === 'loading' && state.ticket === event.ticket
      ? { kind: 'active', ticket: event.ticket, current: { engine: event.engine, snapshot: event.snapshot } } : state;
    case 'update': return state.kind === 'active' && state.current.engine === event.engine
      ? { ...state, current: { engine: event.engine, snapshot: event.snapshot } } : state;
    case 'stop': return state.kind === 'idle' ? state : { kind: 'idle' };
  }
}
