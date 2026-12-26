import type { SharingState } from '@/generated/protocol';
import {
  describeViewerPhase,
  INITIAL_VIEWER_PHASE,
  viewerTransition,
  type ViewerEvent,
  type ViewerMedia,
  type ViewerPhase,
} from './viewer-machine';

function run(phase: ViewerPhase, ...events: ViewerEvent[]): ViewerPhase {
  return events.reduce(viewerTransition, phase);
}

function authenticated(
  overrides: Partial<Extract<ViewerEvent, { type: 'authenticated' }>> = {},
): ViewerEvent {
  return {
    type: 'authenticated',
    approved: true,
    presenterConnected: true,
    sharing: 'live',
    newPeer: false,
    ...overrides,
  };
}

function admitted(
  media: ViewerMedia,
  overrides: Partial<Extract<ViewerPhase, { kind: 'admitted' }>> = {},
): ViewerPhase {
  return {
    kind: 'admitted',
    media,
    presenter: 'online',
    sharing: 'live',
    reconnecting: false,
    ...overrides,
  };
}

function pending(sharing: SharingState = 'live'): ViewerPhase {
  return { kind: 'pending', sharing, reconnecting: false };
}

const JOINING: ViewerPhase = { kind: 'joining', retrying: false, friendsOnly: false };

describe('viewer machine: admission', () => {
  it('joins from idle and ignores a second join', () => {
    const joining = viewerTransition(INITIAL_VIEWER_PHASE, { type: 'join' });
    expect(joining).toEqual(JOINING);
    expect(viewerTransition(joining, { type: 'join' })).toBe(joining);
  });

  it('waits for approval when authenticated as pending', () => {
    expect(run(INITIAL_VIEWER_PHASE, { type: 'join' }, authenticated({ approved: false, sharing: 'idle' })))
      .toEqual(pending('idle'));
  });

  it('is admitted directly in a public room and awaits the first offer', () => {
    expect(run(INITIAL_VIEWER_PHASE, { type: 'join' }, authenticated())).toEqual(admitted('awaiting-offer'));
  });

  it('is admitted on approval with the presenter online and the sharing state it tracked', () => {
    const waiting = run(pending('idle'), { type: 'sharing', sharing: 'paused' });
    expect(viewerTransition(waiting, { type: 'approved' }))
      .toEqual(admitted('awaiting-offer', { sharing: 'paused' }));
  });

  it('ignores approval outside pending', () => {
    const live = admitted('connected');
    expect(viewerTransition(live, { type: 'approved' })).toBe(live);
  });

  it('ends on a presenter rejection', () => {
    expect(viewerTransition(pending(), { type: 'rejected', expired: false }))
      .toEqual({ kind: 'ended', reason: 'rejected' });
  });

  it('ends with its own reason when the server times a pending request out', () => {
    expect(viewerTransition(pending(), { type: 'rejected', expired: true }))
      .toEqual({ kind: 'ended', reason: 'request-expired' });
  });

  it('ends on removal, room closure, room expiry, and a refusal', () => {
    const live = admitted('connected');
    expect(viewerTransition(live, { type: 'kicked' })).toEqual({ kind: 'ended', reason: 'kicked' });
    expect(viewerTransition(live, { type: 'room-closed' })).toEqual({ kind: 'ended', reason: 'room-ended' });
    expect(viewerTransition(live, { type: 'room-expired' })).toEqual({ kind: 'ended', reason: 'room-expired' });
    expect(viewerTransition(JOINING, { type: 'failed', failure: 'room_full' }))
      .toEqual({ kind: 'ended', reason: 'failed', failure: 'room_full' });
    expect(viewerTransition(live, { type: 'failed', failure: 'lost' }))
      .toEqual({ kind: 'ended', reason: 'failed', failure: 'lost' });
    expect(viewerTransition(INITIAL_VIEWER_PHASE, { type: 'failed', failure: 'lost' })).toBe(INITIAL_VIEWER_PHASE);
  });

  it('ends the same way whether the room event or a refusal reports the end', () => {
    expect(viewerTransition(JOINING, { type: 'failed', failure: 'room_closed' }))
      .toEqual({ kind: 'ended', reason: 'room-ended' });
    expect(viewerTransition(JOINING, { type: 'failed', failure: 'room_expired' }))
      .toEqual({ kind: 'ended', reason: 'room-expired' });
  });

  it('calls a room friends-only because it asked who the viewer is, never because a link failed', () => {
    const refused: ViewerEvent = { type: 'failed', failure: 'authentication_failed' };
    expect(viewerTransition(JOINING, refused))
      .toEqual({ kind: 'ended', reason: 'failed', failure: 'authentication_failed' });

    const asked = viewerTransition(JOINING, { type: 'identity-asked', known: true });
    expect(asked).toEqual({ kind: 'joining', retrying: false, friendsOnly: true });
    expect(viewerTransition(asked, refused)).toEqual({ kind: 'ended', reason: 'failed', failure: 'not-on-list' });
    expect(viewerTransition(asked, { type: 'failed', failure: 'room_full' }))
      .toEqual({ kind: 'ended', reason: 'failed', failure: 'room_full' });
    expect(viewerTransition(asked, authenticated())).toEqual(admitted('awaiting-offer'));
  });

  it('ends at once when a friends-only room asks a browser without an identity', () => {
    expect(viewerTransition(JOINING, { type: 'identity-asked', known: false }))
      .toEqual({ kind: 'ended', reason: 'failed', failure: 'friends-only' });
    const live = admitted('connected', { reconnecting: true });
    expect(viewerTransition(live, { type: 'identity-asked', known: true })).toBe(live);
    expect(viewerTransition(live, { type: 'identity-asked', known: false }))
      .toEqual({ kind: 'ended', reason: 'failed', failure: 'friends-only' });
  });

  it('names a failure in diagnostics', () => {
    expect(describeViewerPhase({ kind: 'ended', reason: 'failed', failure: 'lost' })).toBe('ended, failed: lost');
    expect(describeViewerPhase({ kind: 'ended', reason: 'kicked' })).toBe('ended, kicked');
  });

  it('keeps ended final whatever arrives afterwards', () => {
    const ended = viewerTransition(admitted('connected'), { type: 'kicked' });
    const after = run(
      ended,
      { type: 'join' },
      { type: 'leave' },
      authenticated(),
      { type: 'approved' },
      { type: 'offer' },
      { type: 'connection', state: 'connected' },
      { type: 'room-closed' },
      { type: 'identity-asked', known: false },
      { type: 'failed', failure: 'lost' },
    );
    expect(after).toBe(ended);
  });

  it('returns to idle on leave so a remount can join again', () => {
    expect(viewerTransition(admitted('connected'), { type: 'leave' })).toBe(INITIAL_VIEWER_PHASE);
    expect(run(INITIAL_VIEWER_PHASE, { type: 'join' }, { type: 'leave' }, { type: 'join' }))
      .toEqual(JOINING);
  });
});

describe('viewer machine: signaling', () => {
  it('shows a retry while signaling backs off before the first authentication', () => {
    const retrying = viewerTransition(JOINING, { type: 'signaling', state: 'reconnecting' });
    expect(retrying).toEqual({ ...JOINING, retrying: true });
    expect(viewerTransition(retrying, { type: 'signaling', state: 'authenticating' })).toEqual(JOINING);
  });

  it('marks an admitted viewer reconnecting until it authenticates again, keeping media', () => {
    const dropped = run(
      admitted('connected'),
      { type: 'signaling', state: 'reconnecting' },
      { type: 'signaling', state: 'authenticating' },
    );
    expect(dropped).toEqual(admitted('connected', { reconnecting: true }));
    expect(viewerTransition(dropped, authenticated())).toEqual(admitted('connected'));
  });

  it('marks a pending viewer reconnecting', () => {
    expect(viewerTransition(pending(), { type: 'signaling', state: 'reconnecting' }))
      .toEqual({ kind: 'pending', sharing: 'live', reconnecting: true });
  });

  it('ignores its own teardown and the failure the server explains next', () => {
    const live = admitted('connected');
    expect(viewerTransition(live, { type: 'signaling', state: 'closed' })).toBe(live);
    expect(viewerTransition(live, { type: 'signaling', state: 'failed' })).toBe(live);
  });

  it('awaits a fresh offer when a fresh authentication replaced the old peer', () => {
    expect(viewerTransition(admitted('connected'), authenticated({ newPeer: true })))
      .toEqual(admitted('awaiting-offer'));
  });

  it('drops back to pending when a fresh authentication lands in an approval queue', () => {
    expect(viewerTransition(admitted('connected'), authenticated({ approved: false, newPeer: true })))
      .toEqual(pending());
  });
});

describe('viewer machine: presenter', () => {
  it('goes offline and back online with the presenter signaling events', () => {
    const offline = viewerTransition(admitted('connected'), { type: 'presenter', online: false });
    expect(offline).toEqual(admitted('connected', { presenter: 'offline' }));
    expect(viewerTransition(offline, { type: 'presenter', online: true })).toEqual(admitted('connected'));
  });

  it('seeds the presenter from the snapshot on every authentication', () => {
    const offline = admitted('connected', { presenter: 'offline' });
    expect(viewerTransition(offline, authenticated({ presenterConnected: true }))).toEqual(admitted('connected'));
    expect(viewerTransition(admitted('connected'), authenticated({ presenterConnected: false })))
      .toEqual(admitted('connected', { presenter: 'offline' }));
  });

  it('clears a missed presenter:resumed when the presenter sends an offer', () => {
    const offline = admitted('recovering', { presenter: 'offline' });
    expect(viewerTransition(offline, { type: 'offer' })).toEqual(admitted('recovering'));
  });
});

describe('viewer machine: media', () => {
  it('negotiates from the first offer and is connected once the connection is', () => {
    const negotiating = viewerTransition(admitted('awaiting-offer'), { type: 'offer' });
    expect(negotiating).toEqual(admitted('negotiating'));
    expect(viewerTransition(negotiating, { type: 'connection', state: 'connecting' })).toBe(negotiating);
    expect(viewerTransition(negotiating, { type: 'connection', state: 'connected' })).toEqual(admitted('connected'));
  });

  it('stays connected through a renegotiation offer on a connected peer', () => {
    // Sharing starting after viewers joined an idle room is a plain re-offer
    // on the connected peer, which never changes the connection state.
    const live = admitted('connected', { sharing: 'idle' });
    const started = run(live, { type: 'sharing', sharing: 'live' }, { type: 'offer' });
    expect(started).toEqual(admitted('connected', { sharing: 'live' }));
  });

  it('is recovering, not live, while the connection is failed or disconnected', () => {
    const live = admitted('connected');
    expect(viewerTransition(live, { type: 'connection', state: 'failed' })).toEqual(admitted('recovering'));
    expect(viewerTransition(live, { type: 'connection', state: 'disconnected' })).toEqual(admitted('recovering'));
  });

  it('stays recovering while an ICE restart or a rebuilt connection is connecting', () => {
    const recovering = admitted('recovering');
    expect(viewerTransition(recovering, { type: 'connection', state: 'connecting' })).toBe(recovering);
    expect(viewerTransition(admitted('connected'), { type: 'connection', state: 'new' }))
      .toEqual(admitted('recovering'));
    expect(viewerTransition(recovering, { type: 'connection', state: 'connected' })).toEqual(admitted('connected'));
  });

  it('treats a failed first negotiation as a recovery', () => {
    expect(viewerTransition(admitted('negotiating'), { type: 'connection', state: 'failed' }))
      .toEqual(admitted('recovering'));
  });

  it('recovers a connection that the browser closed', () => {
    const closed = { type: 'connection', state: 'closed' } as const;
    expect(viewerTransition(admitted('connected'), closed)).toEqual(admitted('recovering'));
    const negotiating = admitted('negotiating');
    expect(viewerTransition(negotiating, closed)).toBe(negotiating);
  });

  it('ignores media and presenter events before admission', () => {
    const waiting = pending();
    expect(run(waiting, { type: 'offer' }, { type: 'connection', state: 'connected' }, { type: 'presenter', online: false }))
      .toBe(waiting);
  });
});
