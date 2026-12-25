import type { ErrorCode, SharingState } from '@/generated/protocol';
import type { SignalingState } from '@/lib/signaling/signaling-client';

/**
 * The media connection to the presenter, derived only from the
 * `RTCPeerConnectionState` (and from whether a connection exists yet), never
 * from offers.
 */
export type ViewerMedia = 'awaiting-offer' | 'negotiating' | 'connected' | 'recovering';

/** The presenter or the room ended this viewer's stay. */
export type ViewerEndReason =
  | 'rejected'
  | 'request-expired'
  | 'kicked'
  | 'room-ended'
  | 'room-expired';

/** Why this viewer could not get in, or could not stay: the server's code, or
 *  `lost`           the server stayed out of reach for too long
 *  `unsupported`    this browser cannot play the stream
 *  `friends-only`   the room asks who you are and this browser has no identity
 *  `not-on-list`    the room asked, and does not know this identity */
export type ViewerFailure = ErrorCode | 'lost' | 'unsupported' | 'friends-only' | 'not-on-list';

/**
 * Where this viewer is in the room. `ViewerSession` feeds it events from
 * signaling, the server, and the media connection, and performs the effects of
 * each state change.
 *
 *   idle ──join──▶ joining
 *   joining ──authenticated (pending)──▶ pending
 *   joining | pending ──authenticated (approved)──▶ admitted
 *   pending ──approved──▶ admitted
 *   pending | admitted ──authenticated──▶ re-derived from the snapshot (a resume keeps media)
 *   joining | pending | admitted ──failed | rejected | kicked | room-closed | room-expired──▶ ended
 *   joining | pending | admitted ──identity-asked, and this browser has none──▶ ended (friends-only)
 *   idle | joining | pending | admitted ──leave──▶ idle
 *
 * Inside the live states:
 *   joining.retrying       signaling is in its reconnect backoff before the first authentication
 *   joining.friendsOnly    the room asked for this viewer's identity, which only a friends-only room
 *                          does; a refusal after that is about its list, not about the link
 *   *.reconnecting         this viewer's signaling dropped; cleared by re-authentication, media untouched
 *   admitted.presenter     seeded from `snapshot.presenterConnected` on every authentication, then
 *                          `presenter:disconnected` → offline; `presenter:resumed` or any presenter offer → online
 *   admitted.media         awaiting-offer ──offer──▶ negotiating ──connected──▶ connected
 *                          connected | recovering ──new | connecting | disconnected | failed | closed──▶ recovering
 *                          negotiating ──disconnected | failed──▶ recovering ──connected──▶ connected
 *                          an offer on an existing connection leaves media unchanged
 *
 * Terminal: `ended`, which ignores every event. Entering it tears down media
 * and signaling.
 */
export type ViewerPhase =
  | { kind: 'idle' }
  | { kind: 'joining'; retrying: boolean; friendsOnly: boolean }
  | { kind: 'pending'; sharing: SharingState; reconnecting: boolean }
  | {
      kind: 'admitted';
      media: ViewerMedia;
      presenter: 'online' | 'offline';
      sharing: SharingState;
      reconnecting: boolean;
    }
  | { kind: 'ended'; reason: ViewerEndReason }
  | { kind: 'ended'; reason: 'failed'; failure: ViewerFailure };

export type ViewerEvent =
  /** The viewer asked to join (or the invitation auto-joins). */
  | { type: 'join' }
  /** The viewer left, or the page tore the session down. */
  | { type: 'leave' }
  | { type: 'signaling'; state: SignalingState }
  /**
   * `auth:succeeded`, fresh or resumed. `newPeer` is true when a fresh
   * authentication replaced an expired resume, orphaning the old media.
   */
  | {
      type: 'authenticated';
      approved: boolean;
      presenterConnected: boolean;
      sharing: SharingState;
      newPeer: boolean;
    }
  /** The room asked who this viewer is; `known` when this browser can answer. */
  | { type: 'identity-asked'; known: boolean }
  | { type: 'failed'; failure: ViewerFailure }
  | { type: 'approved' }
  /** `expired`: the server timed the request out rather than the presenter rejecting it. */
  | { type: 'rejected'; expired: boolean }
  | { type: 'kicked' }
  | { type: 'room-closed' }
  | { type: 'room-expired' }
  | { type: 'sharing'; sharing: SharingState }
  | { type: 'presenter'; online: boolean }
  /** The presenter sent an offer, initial or renegotiation. */
  | { type: 'offer' }
  | { type: 'connection'; state: RTCPeerConnectionState };

export const INITIAL_VIEWER_PHASE: ViewerPhase = { kind: 'idle' };

/** The pure transition function; returns `phase` itself when nothing changes. */
export function viewerTransition(phase: ViewerPhase, event: ViewerEvent): ViewerPhase {
  if (phase.kind === 'ended') return phase;
  switch (event.type) {
    case 'join':
      return phase.kind === 'idle' ? { kind: 'joining', retrying: false, friendsOnly: false } : phase;
    case 'leave':
      return phase.kind === 'idle' ? phase : INITIAL_VIEWER_PHASE;
    case 'signaling':
      return onSignaling(phase, event.state);
    case 'authenticated':
      return onAuthenticated(phase, event);
    case 'identity-asked':
      if (!event.known) return fail(phase, 'friends-only');
      return phase.kind === 'joining' ? { ...phase, friendsOnly: true } : phase;
    case 'failed':
      return fail(phase, event.failure);
    case 'approved':
      return phase.kind === 'pending'
        ? {
            kind: 'admitted',
            media: 'awaiting-offer',
            // Only a connected presenter can approve.
            presenter: 'online',
            sharing: phase.sharing,
            reconnecting: phase.reconnecting,
          }
        : phase;
    case 'rejected':
      return end(phase, event.expired ? 'request-expired' : 'rejected');
    case 'kicked':
      return end(phase, 'kicked');
    case 'room-closed':
      return end(phase, 'room-ended');
    case 'room-expired':
      return end(phase, 'room-expired');
    case 'sharing':
      return (phase.kind === 'pending' || phase.kind === 'admitted') && phase.sharing !== event.sharing
        ? { ...phase, sharing: event.sharing }
        : phase;
    case 'presenter': {
      if (phase.kind !== 'admitted') return phase;
      const presenter = event.online ? 'online' : 'offline';
      return phase.presenter === presenter ? phase : { ...phase, presenter };
    }
    case 'offer': {
      if (phase.kind !== 'admitted') return phase;
      // The server routes an offer only while the presenter's signaling is
      // up, so it also proves the presenter is back even if
      // `presenter:resumed` was missed.
      const media = phase.media === 'awaiting-offer' ? 'negotiating' : phase.media;
      return media === phase.media && phase.presenter === 'online'
        ? phase
        : { ...phase, media, presenter: 'online' };
    }
    case 'connection': {
      if (phase.kind !== 'admitted') return phase;
      const media = mediaAfter(phase.media, event.state);
      return media === phase.media ? phase : { ...phase, media };
    }
  }
}

function onSignaling(phase: ViewerPhase, state: SignalingState): ViewerPhase {
  switch (phase.kind) {
    case 'joining': {
      const retrying = state === 'reconnecting';
      return phase.retrying === retrying ? phase : { ...phase, retrying };
    }
    case 'pending':
    case 'admitted': {
      // `closed` is this session's own teardown and `failed` is followed by
      // the `auth:failed` that ends the session; neither changes the flag.
      if (state === 'closed' || state === 'failed' || state === 'idle') return phase;
      const reconnecting = state !== 'connected';
      return phase.reconnecting === reconnecting ? phase : { ...phase, reconnecting };
    }
    case 'idle':
    case 'ended':
      return phase;
  }
}

function onAuthenticated(
  phase: ViewerPhase,
  event: Extract<ViewerEvent, { type: 'authenticated' }>,
): ViewerPhase {
  if (phase.kind === 'idle' || phase.kind === 'ended') return phase;
  if (!event.approved) {
    return { kind: 'pending', sharing: event.sharing, reconnecting: false };
  }
  // A resume keeps the running media connection; anything else awaits the
  // presenter's offer for this peer.
  const media = phase.kind === 'admitted' && !event.newPeer ? phase.media : 'awaiting-offer';
  return {
    kind: 'admitted',
    media,
    presenter: event.presenterConnected ? 'online' : 'offline',
    sharing: event.sharing,
    reconnecting: false,
  };
}

function mediaAfter(media: ViewerMedia, state: RTCPeerConnectionState): ViewerMedia {
  switch (state) {
    case 'connected':
      return 'connected';
    case 'disconnected':
    case 'failed':
      return 'recovering';
    case 'new':
    case 'connecting':
    case 'closed':
      // Once media has flowed, any connection that is not connected (an ICE
      // restart in progress, a rebuilt connection, or one the browser closed
      // because the computer went to sleep) is a recovery.
      return media === 'connected' || media === 'recovering' ? 'recovering' : 'negotiating';
  }
}

function end(phase: ViewerPhase, reason: ViewerEndReason): ViewerPhase {
  return phase.kind === 'idle' ? phase : { kind: 'ended', reason };
}

function fail(phase: ViewerPhase, failure: ViewerFailure): ViewerPhase {
  if (phase.kind === 'idle') return phase;
  // Refusals that only repeat what a room event says end the same way.
  if (failure === 'room_closed') return end(phase, 'room-ended');
  if (failure === 'room_expired') return end(phase, 'room-expired');
  const unlisted = failure === 'authentication_failed' && phase.kind === 'joining' && phase.friendsOnly;
  return { kind: 'ended', reason: 'failed', failure: unlisted ? 'not-on-list' : failure };
}

/** A short, stable description for diagnostics. */
export function describeViewerPhase(phase: ViewerPhase): string {
  switch (phase.kind) {
    case 'idle':
      return 'idle';
    case 'joining':
      return phase.retrying ? 'joining, retrying' : 'joining';
    case 'pending':
      return phase.reconnecting ? 'waiting for approval, reconnecting' : 'waiting for approval';
    case 'admitted':
      return [
        `admitted, media ${phase.media}`,
        `presenter ${phase.presenter}`,
        `sharing ${phase.sharing}`,
        ...(phase.reconnecting ? ['reconnecting'] : []),
      ].join(', ');
    case 'ended':
      return phase.reason === 'failed' ? `ended, failed: ${phase.failure}` : `ended, ${phase.reason}`;
  }
}
