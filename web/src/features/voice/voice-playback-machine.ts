/** Device scans can suspend a named route, never substitute another one.
 * Before the first scan, setSinkId must still confirm an explicit choice. */
export type Output = { kind: 'available' | 'missing'; id: string };

export function outputRoute(id: string, devices?: readonly Pick<MediaDeviceInfo, 'deviceId' | 'kind'>[]): Output {
  return id && devices && !devices.some(d => d.kind === 'audiooutput' && d.deviceId === id)
    ? { kind: 'missing', id } : { kind: 'available', id };
}

/**
 * A missing output leaves new elements waiting without a stream until
 * replaced on a route change. Other elements start routing immediately.
 * A successful route allows the mixer to unmute before play starts.
 * Playback success enters playing, where a paused element can resume
 * on wake. Either failure blocks until explicit retry. Only the current
 * attempt may complete. Detach is terminal and always silent.
 */
export type Playback =
  | { kind: 'waiting' }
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
  if (state.kind === 'waiting') return state;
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
