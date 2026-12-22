export const WATCH_LIMIT = 2;

/** One call starts empty. Watch selects up to two published screen SIDs.
 * Stop or a roster change removes selections. Stale buttons cannot select
 * replacement publications. Leaving is terminal and discards all choices. */
export type Viewing =
  | { kind: 'empty' }
  | { kind: 'watching'; ids: readonly string[] }
  | { kind: 'closed' };

type Event =
  | { kind: 'watch'; id: string; available: readonly string[] }
  | { kind: 'stop'; id: string }
  | { kind: 'roster'; available: readonly string[] }
  | { kind: 'leave' };

export function viewing(state: Viewing, event: Event): Viewing {
  if (state.kind === 'closed') return state;
  if (event.kind === 'leave') return { kind: 'closed' };
  const ids = state.kind === 'watching' ? state.ids : [];
  if (event.kind === 'watch') {
    if (!event.available.includes(event.id) || ids.includes(event.id) || ids.length >= WATCH_LIMIT) return state;
    return { kind: 'watching', ids: [...ids, event.id] };
  }
  const kept = ids.filter(id => event.kind === 'stop' ? id !== event.id : event.available.includes(id));
  if (kept.length === ids.length) return state;
  return kept.length ? { kind: 'watching', ids: kept } : { kind: 'empty' };
}
