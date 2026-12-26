import { SCREEN_WATCH_LIMIT as WATCH_LIMIT } from '@/generated/protocol';

export { WATCH_LIMIT };

/** One call starts empty. Watch selects up to four advertised screen IDs, which
 * stay in the order they were chosen. One that is watched instead of another
 * takes its place, or the free one if the other ended meanwhile. Stop or a
 * roster change removes selections. Stale buttons cannot select replacement
 * publications. Leaving is terminal and discards all choices. */
export type Viewing =
  | { kind: 'empty' }
  | { kind: 'watching'; ids: readonly string[] }
  | { kind: 'closed' };

type Event =
  | { kind: 'watch'; id: string; instead?: string; available: readonly string[] }
  | { kind: 'stop'; id: string }
  | { kind: 'roster'; available: readonly string[] }
  | { kind: 'leave' };

export function viewing(state: Viewing, event: Event): Viewing {
  if (state.kind === 'closed') return state;
  if (event.kind === 'leave') return { kind: 'closed' };
  const ids = state.kind === 'watching' ? state.ids : [];
  if (event.kind === 'watch') {
    const { id, instead, available } = event;
    if (!available.includes(id) || ids.includes(id)) return state;
    if (instead !== undefined && ids.includes(instead)) return { kind: 'watching', ids: ids.map(old => old === instead ? id : old) };
    return ids.length < WATCH_LIMIT ? { kind: 'watching', ids: [...ids, id] } : state;
  }
  const kept = ids.filter(id => event.kind === 'stop' ? id !== event.id : event.available.includes(id));
  if (kept.length === ids.length) return state;
  return kept.length ? { kind: 'watching', ids: kept } : { kind: 'empty' };
}
