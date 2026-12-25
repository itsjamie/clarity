import type { RequestFailureReason } from './notice-machine';

/**
 * A change to how many people may watch. It is sent as soon as it is picked.
 *
 *   any     --SENT(id, n)-->       sending(n, id)
 *   any     --UNSENT-->            failed(not-connected)
 *   sending --ACKNOWLEDGED(id)-->  settled
 *   sending --FAILED(id, code)-->  failed(code)
 *   sending --AUTH_SUCCEEDED-->    settled   (its reply may be lost; the snapshot says what holds)
 *
 * Invariants: the room's own limit shows unless a change is on its way, so what is on screen is
 * never a limit nobody asked for. A reply to an earlier request changes nothing. No terminal state.
 */
export type ViewerLimitChange =
  | { kind: 'settled' }
  | { kind: 'sending'; requestId: string; limit: number }
  | { kind: 'failed'; reason: RequestFailureReason };

export type ViewerLimitEvent =
  | { type: 'SENT'; requestId: string; limit: number }
  | { type: 'UNSENT' }
  | { type: 'ACKNOWLEDGED'; requestId: string }
  | { type: 'FAILED'; requestId: string; reason: RequestFailureReason }
  | { type: 'AUTH_SUCCEEDED' };

export const LIMIT_SETTLED: ViewerLimitChange = { kind: 'settled' };

export function viewerLimitTransition(change: ViewerLimitChange, event: ViewerLimitEvent): ViewerLimitChange {
  switch (event.type) {
    case 'SENT':
      return { kind: 'sending', requestId: event.requestId, limit: event.limit };
    case 'UNSENT':
      return { kind: 'failed', reason: 'not-connected' };
    case 'ACKNOWLEDGED':
      return change.kind === 'sending' && change.requestId === event.requestId ? LIMIT_SETTLED : change;
    case 'FAILED':
      return change.kind === 'sending' && change.requestId === event.requestId
        ? { kind: 'failed', reason: event.reason }
        : change;
    case 'AUTH_SUCCEEDED':
      return change.kind === 'sending' ? LIMIT_SETTLED : change;
  }
}

/** The limit to show, given the one the room has. */
export function shownLimit(change: ViewerLimitChange, roomLimit: number): number {
  return change.kind === 'sending' ? change.limit : roomLimit;
}
