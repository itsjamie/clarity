import type { PeerSnapshot, RoomSnapshot } from '@/generated/protocol';
import {
  hasPendingAction,
  initialNoticeState,
  noticeTransition,
  type NoticeEvent,
  type NoticeState,
} from './notice-machine';

describe('notice machine', () => {
  it('tracks a sent action until the snapshot settles it', () => {
    const sent = run(initialNoticeState, {
      type: 'SENT',
      requestId: 'approve-1',
      action: { kind: 'approve', peerId: 'ada' },
    });
    expect(hasPendingAction(sent, 'ada')).toBe(true);

    const stillPending = noticeTransition(sent, { type: 'SNAPSHOT', snapshot: room({ pending: ['ada'] }) });
    expect(stillPending).toBe(sent);

    const settled = run(sent, { type: 'SNAPSHOT', snapshot: room({ approved: ['ada'] }) });
    expect(hasPendingAction(settled, 'ada')).toBe(false);
  });

  it('settles a kick once the viewer is no longer approved', () => {
    const sent = run(initialNoticeState, {
      type: 'SENT',
      requestId: 'kick-1',
      action: { kind: 'kick', peerId: 'ada' },
    });
    expect(hasPendingAction(run(sent, { type: 'SNAPSHOT', snapshot: room({ approved: ['ada'] }) }), 'ada'))
      .toBe(true);
    expect(hasPendingAction(run(sent, { type: 'SNAPSHOT', snapshot: room({}) }), 'ada')).toBe(false);
  });

  it('shows a failure while the action is still unsettled', () => {
    const failed = run(
      initialNoticeState,
      { type: 'SENT', requestId: 'approve-1', action: { kind: 'approve', peerId: 'ada' } },
      { type: 'FAILED', requestId: 'approve-1', code: 'room_full', snapshot: room({ pending: ['ada'] }) },
    );
    expect(failed.pending).toEqual({});
    expect(failed.notice).toEqual({
      kind: 'request-failed',
      requestId: 'approve-1',
      action: { kind: 'approve', peerId: 'ada' },
      reason: 'room_full',
    });
  });

  it('drops the failure of a duplicate approve the snapshot already settled', () => {
    const failed = run(
      initialNoticeState,
      { type: 'SENT', requestId: 'approve-2', action: { kind: 'approve', peerId: 'ada' } },
      {
        type: 'FAILED',
        requestId: 'approve-2',
        code: 'authorization_denied',
        snapshot: room({ approved: ['ada'] }),
      },
    );
    expect(failed.notice).toBeNull();
    expect(failed.pending).toEqual({});
  });

  it('ignores errors for requests it did not send', () => {
    // An ICE candidate routed to a viewer who already disconnected.
    const state = noticeTransition(initialNoticeState, {
      type: 'FAILED',
      requestId: 'candidate-1',
      code: 'internal',
      snapshot: room({}),
    });
    expect(state).toBe(initialNoticeState);
  });

  it('clears a failure once its viewer has moved on', () => {
    const failed = run(
      initialNoticeState,
      { type: 'SENT', requestId: 'approve-1', action: { kind: 'approve', peerId: 'ada' } },
      { type: 'FAILED', requestId: 'approve-1', code: 'room_full', snapshot: room({ pending: ['ada'] }) },
    );
    expect(run(failed, { type: 'SNAPSHOT', snapshot: room({ pending: ['ada'] }) }).notice).not.toBeNull();
    expect(run(failed, { type: 'SNAPSHOT', snapshot: room({}) }).notice).toBeNull();
  });

  it('reports an action that could not be sent', () => {
    const unsent = run(initialNoticeState, {
      type: 'UNSENT',
      requestId: 'reject-1',
      action: { kind: 'reject', peerId: 'ada' },
    });
    expect(unsent.notice).toMatchObject({ kind: 'request-failed', reason: 'not-connected' });
    expect(unsent.pending).toEqual({});
  });

  it('forgets pending actions on a new authentication', () => {
    const authenticated = run(
      initialNoticeState,
      { type: 'SENT', requestId: 'approve-1', action: { kind: 'approve', peerId: 'ada' } },
      { type: 'AUTH_SUCCEEDED' },
    );
    expect(hasPendingAction(authenticated, 'ada')).toBe(false);
  });

  it('keeps capture errors until a capture settles or the presenter dismisses them', () => {
    const failed = run(initialNoticeState, { type: 'CAPTURE_FAILED', problem: 'blocked', changing: true });
    expect(failed.notice).toEqual({ kind: 'capture-error', problem: 'blocked', changing: true });
    expect(run(failed, { type: 'SNAPSHOT', snapshot: room({}) }).notice).toEqual(failed.notice);
    expect(run(failed, { type: 'CAPTURE_SETTLED' }).notice).toBeNull();
    expect(run(failed, { type: 'DISMISSED' }).notice).toBeNull();
  });

  it('leaves a request failure in place when a capture settles', () => {
    const unsent = run(
      initialNoticeState,
      { type: 'UNSENT', requestId: 'kick-1', action: { kind: 'kick', peerId: 'ada' } },
      { type: 'CAPTURE_SETTLED' },
    );
    expect(unsent.notice?.kind).toBe('request-failed');
  });
});

function run(state: NoticeState, ...events: NoticeEvent[]): NoticeState {
  return events.reduce(noticeTransition, state);
}

function room({ pending = [], approved = [] }: { pending?: string[]; approved?: string[] }): RoomSnapshot {
  return {
    roomId: 'room',
    lifecycle: 'open',
    sharingState: 'idle',
    accessPolicy: 'approvalRequired',
    maximumViewers: 4,
    expiresAt: '2026-01-01T00:00:00Z',
    expiresInSeconds: 3_600,
    presenterConnected: true,
    pendingViewers: pending.map((peerId) => viewer(peerId, 'pending')),
    approvedViewers: approved.map((peerId) => viewer(peerId, 'approved')),
  };
}

function viewer(peerId: string, viewerState: PeerSnapshot['viewerState']): PeerSnapshot {
  return {
    peerId,
    displayName: peerId,
    role: 'viewer',
    viewerState,
    connected: true,
    joinedAt: '2026-01-01T00:00:00Z',
    friendCode: null,
  };
}
