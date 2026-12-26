import type { ErrorCode, RoomSnapshot } from '@/generated/protocol';
import type { CaptureProblem } from '@/lib/media/capture-problem';

/** A presenter decision about one viewer, sent to the server. */
export interface ViewerAction {
  kind: 'approve' | 'reject' | 'kick';
  peerId: string;
}

/** Why a request did not take effect: the server's code, or a send while offline. */
export type RequestFailureReason = ErrorCode | 'not-connected';

/** The one notice above the stage. */
export type PresenterNotice =
  /** `changing`: a new source was asked for, and the old one is still shared. */
  | { kind: 'capture-error'; problem: CaptureProblem; changing: boolean }
  | {
      kind: 'request-failed';
      requestId: string;
      action: ViewerAction;
      reason: RequestFailureReason;
    };

/**
 * Viewer actions awaiting the server, and the notice their failures (or a
 * capture failure) leave on the stage.
 *
 *   SENT(id, action)      --> pending += id
 *   UNSENT(id, action)    --> notice request-failed(not-connected)
 *   FAILED(id, code)      --> pending -= id; notice request-failed(code),
 *                             unless the snapshot already settled the action
 *   SNAPSHOT              --> pending -= settled; a settled request-failed clears
 *   AUTH_SUCCEEDED        --> pending = {} (acknowledgements may have been lost)
 *   CAPTURE_FAILED        --> notice capture-error
 *   CAPTURE_SETTLED       --> a capture-error notice clears
 *   DISMISSED             --> notice cleared
 *
 * The server acknowledges approve, reject and kick with a room snapshot and no
 * request id, so an action is settled once the snapshot no longer shows its
 * viewer where the action found them (approve and reject: pending; kick:
 * approved). Invariant: a failure is shown only while its action is unsettled,
 * so a duplicate approve or a viewer who already left never leaves an error.
 */
export interface NoticeState {
  pending: Readonly<Record<string, ViewerAction>>;
  notice: PresenterNotice | null;
}

export type NoticeEvent =
  | { type: 'SENT'; requestId: string; action: ViewerAction }
  | { type: 'UNSENT'; requestId: string; action: ViewerAction }
  | { type: 'FAILED'; requestId: string; code: ErrorCode; snapshot: RoomSnapshot | null }
  | { type: 'SNAPSHOT'; snapshot: RoomSnapshot }
  | { type: 'AUTH_SUCCEEDED' }
  | { type: 'CAPTURE_FAILED'; problem: CaptureProblem; changing: boolean }
  | { type: 'CAPTURE_SETTLED' }
  | { type: 'DISMISSED' };

export const initialNoticeState: NoticeState = { pending: {}, notice: null };

export function noticeTransition(state: NoticeState, event: NoticeEvent): NoticeState {
  switch (event.type) {
    case 'SENT':
      return { ...state, pending: { ...state.pending, [event.requestId]: event.action } };
    case 'UNSENT':
      return {
        ...state,
        notice: {
          kind: 'request-failed',
          requestId: event.requestId,
          action: event.action,
          reason: 'not-connected',
        },
      };
    case 'FAILED': {
      const action = state.pending[event.requestId];
      if (!action) return state;
      const pending = { ...state.pending };
      delete pending[event.requestId];
      if (event.snapshot && actionSettled(action, event.snapshot)) return { ...state, pending };
      return {
        pending,
        notice: { kind: 'request-failed', requestId: event.requestId, action, reason: event.code },
      };
    }
    case 'SNAPSHOT': {
      const entries = Object.entries(state.pending);
      const unsettled = entries.filter(([, action]) => !actionSettled(action, event.snapshot));
      const notice = state.notice?.kind === 'request-failed' &&
        actionSettled(state.notice.action, event.snapshot)
        ? null
        : state.notice;
      if (unsettled.length === entries.length && notice === state.notice) return state;
      return { pending: Object.fromEntries(unsettled), notice };
    }
    case 'AUTH_SUCCEEDED':
      return Object.keys(state.pending).length === 0 ? state : { ...state, pending: {} };
    case 'CAPTURE_FAILED':
      return { ...state, notice: { kind: 'capture-error', problem: event.problem, changing: event.changing } };
    case 'CAPTURE_SETTLED':
      return state.notice?.kind === 'capture-error' ? { ...state, notice: null } : state;
    case 'DISMISSED':
      return state.notice ? { ...state, notice: null } : state;
  }
}

/** Whether a request about this viewer is awaiting the server. */
export function hasPendingAction(state: NoticeState, peerId: string): boolean {
  return Object.values(state.pending).some((action) => action.peerId === peerId);
}

function actionSettled(action: ViewerAction, snapshot: RoomSnapshot): boolean {
  const viewers = action.kind === 'kick' ? snapshot.approvedViewers : snapshot.pendingViewers;
  return !viewers.some((viewer) => viewer.peerId === action.peerId);
}
