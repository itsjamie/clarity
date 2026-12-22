type Active = { ticket: symbol; error?: string };

/**
 * Start requests a picker from idle/failed, or switches an existing live
 * capture. A cancelled switch leaves the original running. Accepting the
 * picker retires it and starts publication under the new ticket. Success
 * goes live; pause/resume retain the published source. Stop or capture end
 * returns to idle; capture/publication failure allows retry. If the original
 * ends or fails while a switch is choosing, the open picker becomes the
 * request for a new share. Dispose is
 * terminal. A stale picker, publication or ended event cannot own a new share.
 */
export type ShareState =
  | { kind: 'idle' | 'disposed' }
  | { kind: 'failed'; error: string }
  | { kind: 'requesting'; ticket: symbol }
  | ({ kind: 'live' | 'paused' } & Active)
  | ({ kind: 'switching'; next: symbol } & Active);

type Event =
  | { kind: 'start' | 'selected' | 'ended'; ticket: symbol }
  | { kind: 'failed'; ticket: symbol; error: string }
  | { kind: 'published'; ticket: symbol; error?: string }
  | { kind: 'pause' | 'resume' | 'stop' | 'dispose' };

export function transition(state: ShareState, event: Event): ShareState {
  if (state.kind === 'disposed') return state;
  switch (event.kind) {
    case 'dispose': return { kind: 'disposed' };
    case 'stop': return { kind: 'idle' };
    case 'start':
      if (state.kind === 'idle' || state.kind === 'failed') return { kind: 'requesting', ticket: event.ticket };
      if (state.kind === 'live') return { ...state, kind: 'switching', next: event.ticket };
      return state;
    case 'selected':
      return state.kind === 'switching' && state.next === event.ticket
        ? { kind: 'requesting', ticket: event.ticket } : state;
    case 'published':
      return state.kind === 'requesting' && state.ticket === event.ticket
        ? { kind: 'live', ticket: event.ticket, error: event.error } : state;
    case 'pause': return state.kind === 'live' ? { ...state, kind: 'paused' } : state;
    case 'resume': return state.kind === 'paused' ? { ...state, kind: 'live' } : state;
    case 'ended':
      if (state.kind === 'switching' && state.ticket === event.ticket) return { kind: 'requesting', ticket: state.next };
      return 'ticket' in state && state.ticket === event.ticket ? { kind: 'idle' } : state;
    case 'failed':
      if (state.kind === 'switching' && state.next === event.ticket) {
        return { kind: 'live', ticket: state.ticket, error: event.error };
      }
      if (state.kind === 'switching' && state.ticket === event.ticket) return { kind: 'requesting', ticket: state.next };
      return 'ticket' in state && state.ticket === event.ticket
        ? { kind: 'failed', error: event.error } : state;
  }
}
