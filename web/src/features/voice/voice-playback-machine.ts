/**
 * Each attached audio element starts routing to its selected output.
 * A successful route allows the mixer to unmute before play starts.
 * Playback success enters playing, where a paused element can resume
 * on wake. Either failure blocks until explicit retry. Only the current
 * attempt may complete. Detach is terminal and always silent.
 */
export type Playback =
  | { kind: 'routing'; ticket: symbol }
  | { kind: 'starting'; ticket: symbol }
  | { kind: 'playing' }
  | { kind: 'blocked' }
  | { kind: 'detached' };

type Event =
  | { kind: 'routed' | 'started' | 'failed'; ticket: symbol }
  | { kind: 'retry' | 'paused'; ticket: symbol }
  | { kind: 'detach' };

export function transition(state: Playback, event: Event): Playback {
  if (state.kind === 'detached') return state;
  if (event.kind === 'detach') return { kind: 'detached' };
  if (state.kind === 'blocked' || state.kind === 'playing') {
    return event.kind === (state.kind === 'blocked' ? 'retry' : 'paused')
      ? { kind: 'routing', ticket: event.ticket } : state;
  }
  if (state.ticket !== event.ticket) return state;
  if (event.kind === 'failed') return { kind: 'blocked' };
  if (state.kind === 'routing' && event.kind === 'routed') return { kind: 'starting', ticket: state.ticket };
  if (state.kind === 'starting' && event.kind === 'started') return { kind: 'playing' };
  return state;
}
