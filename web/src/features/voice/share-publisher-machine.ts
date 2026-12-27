/** The computer keeps the browser from its screens, or it just did not work. */
export type ShareProblem = 'blocked' | 'failed';

/** Older servers can report Watch before the first viewer appears in the
 * roster. An enabled layer enters Waiting until that viewer arrives, or
 * Watching immediately in an occupied room. Only Watching for the current
 * video SID permits upload, even if feedback preceded publication. All
 * layers off, last departure or withdrawal returns either to Unwatched.
 * Disposal discards the whole session. */
export type Audience = { kind: 'unwatched' } | { kind: 'waiting'; id: string } | { kind: 'watching'; id: string };

type Quality = { enabled: boolean };
type Subscription = {
  trackSid: string;
  subscribedCodecs: { qualities: Quality[] }[];
  subscribedQualities: Quality[];
};

export type AudienceEvent =
  | { kind: 'quality'; update: Subscription; occupied: boolean }
  | { kind: 'joined' }
  | { kind: 'clear' };

export function audience(state: Audience, video: string | undefined, event: AudienceEvent): Audience {
  if (event.kind === 'clear') return { kind: 'unwatched' };
  if (event.kind === 'joined') {
    if (state.kind !== 'waiting') return state;
    if (video && video !== state.id) return { kind: 'unwatched' };
    return { kind: 'watching', id: state.id };
  }
  const { update, occupied } = event;
  if (video && video !== update.trackSid) return state;
  const { subscribedCodecs, subscribedQualities, trackSid } = update;
  const enabled = subscribedCodecs.length
    ? subscribedCodecs.some(c => c.qualities.some(q => q.enabled))
    : subscribedQualities.some(q => q.enabled);
  if (!enabled) return { kind: 'unwatched' };
  return { kind: occupied ? 'watching' : 'waiting', id: trackSid };
}

/** Nothing is shared. All but idle say why it ended or never began, until that was read. */
export type NotSharing = { kind: 'idle' | 'closed' | 'lost' } | { kind: 'failed'; reason: ShareProblem };

/** What happens to the source of a share that is running. */
type Change =
  | { kind: 'none' | 'refused' }
  | { kind: 'choosing'; next: symbol }
  | { kind: 'taking'; next: symbol; then: 'live' | 'paused' };

/**
 * Start opens the browser's picker. While nothing is shared that is choosing,
 * and cancelling it goes back to what was there before without a word. A
 * selected source is starting until it is published, and then live. Pause and
 * resume keep the source.
 *
 * A running share stays as it is while its owner picks another source.
 * Cancelling changes nothing. The selected source is taking over the published
 * share, so whoever watches goes on watching, and once published it is live
 * even if the share was paused. Pause and resume in between decide how it
 * arrives. When it cannot be taken over, refused says so on the running share
 * until the next change, pause or resume.
 *
 * Stop returns to idle. Dismiss puts closed, lost, failed or refused away and
 * leaves a running share alone. A source that ends without us (its window closed,
 * or the browser's own control stopped it) is closed until the next start or
 * stop, so the page can say so. If it ends while another one is being chosen, the
 * open picker becomes that of a new share, and one that is taking over starts a
 * new share. Failure to capture or publish allows a retry.
 *
 * A call that lost its connection comes back as a new session, and nothing is
 * shared again by itself. That session starts with what `afterLoss` makes of
 * this one: lost, when something was on the air or about to be.
 *
 * Dispose is terminal. A stale picker, publication or ended event cannot own a
 * new share.
 */
export type ShareState =
  | NotSharing
  | { kind: 'choosing'; ticket: symbol; before: NotSharing }
  | { kind: 'starting'; ticket: symbol }
  | { kind: 'live' | 'paused'; ticket: symbol; change: Change }
  | { kind: 'disposed' };

export type ShareEvent =
  | { kind: 'start' | 'cancelled' | 'selected' | 'published' | 'ended'; ticket: symbol }
  | { kind: 'failed'; ticket: symbol; reason: ShareProblem }
  | { kind: 'pause' | 'resume' | 'stop' | 'dismiss' | 'dispose' };

/** Nothing is shared, being chosen or on its way out, so a screen can be offered. */
export function notSharing(kind: ShareState['kind']) {
  return kind === 'idle' || kind === 'closed' || kind === 'lost' || kind === 'failed';
}

/** What is left to say once the connection to the call is lost. What nobody has read yet stays. */
export function afterLoss(state: ShareState): NotSharing {
  switch (state.kind) {
    case 'starting':
    case 'live':
    case 'paused': return { kind: 'lost' };
    case 'choosing': return state.before;
    case 'disposed': return { kind: 'idle' };
    default: return state;
  }
}

/** Whether the source with this ticket is on the air or about to be. */
export function wants(state: ShareState, ticket: symbol): boolean {
  if (state.kind === 'starting') return state.ticket === ticket;
  if (state.kind !== 'live' && state.kind !== 'paused') return false;
  return state.ticket === ticket || (state.change.kind === 'taking' && state.change.next === ticket);
}

export function transition(state: ShareState, event: ShareEvent): ShareState {
  if (state.kind === 'disposed') return state;
  if (event.kind === 'dispose') return { kind: 'disposed' };
  if (event.kind === 'stop') return state.kind === 'idle' ? state : { kind: 'idle' };
  switch (state.kind) {
    case 'idle':
    case 'closed':
    case 'lost':
    case 'failed':
      if (event.kind === 'dismiss' && state.kind !== 'idle') return { kind: 'idle' };
      return event.kind === 'start' ? { kind: 'choosing', ticket: event.ticket, before: state } : state;
    case 'choosing':
      if (!('ticket' in event) || event.ticket !== state.ticket) return state;
      if (event.kind === 'cancelled') return state.before;
      if (event.kind === 'selected') return { kind: 'starting', ticket: state.ticket };
      return event.kind === 'failed' ? { kind: 'failed', reason: event.reason } : state;
    case 'starting':
      if (!('ticket' in event) || event.ticket !== state.ticket) return state;
      if (event.kind === 'published') return { kind: 'live', ticket: state.ticket, change: none };
      if (event.kind === 'ended') return { kind: 'closed' };
      return event.kind === 'failed' ? { kind: 'failed', reason: event.reason } : state;
    case 'live':
    case 'paused':
      return shared(state, event);
  }
}

const none: Change = { kind: 'none' };

function shared(state: Extract<ShareState, { kind: 'live' | 'paused' }>, event: ShareEvent): ShareState {
  const { ticket, change } = state;
  switch (event.kind) {
    case 'pause':
    case 'resume': {
      const kind = event.kind === 'pause' ? 'paused' : 'live';
      if (change.kind !== 'taking') {
        return state.kind === kind ? state : { kind, ticket, change: change.kind === 'refused' ? none : change };
      }
      if (change.then === kind) return state;
      // The old source is about to go. Do not show it again for that moment.
      return { kind: 'paused', ticket, change: { ...change, then: kind } };
    }
    case 'dismiss': return change.kind === 'refused' ? { ...state, change: none } : state;
    case 'start':
      return change.kind === 'none' || change.kind === 'refused'
        ? { ...state, change: { kind: 'choosing', next: event.ticket } } : state;
    case 'ended':
      if (event.ticket !== ticket) break;
      if (change.kind === 'choosing') return { kind: 'choosing', ticket: change.next, before: { kind: 'closed' } };
      return change.kind === 'taking' ? { kind: 'starting', ticket: change.next } : { kind: 'closed' };
    case 'failed':
      if (event.ticket === ticket) return { kind: 'failed', reason: event.reason };
      break;
  }
  if (!('next' in change) || !('ticket' in event) || event.ticket !== change.next) return state;
  switch (event.kind) {
    case 'cancelled': return { ...state, change: none };
    case 'selected': return change.kind === 'choosing'
      ? { ...state, change: { kind: 'taking', next: change.next, then: 'live' } } : state;
    case 'published': return change.kind === 'taking' ? { kind: change.then, ticket: change.next, change: none } : state;
    case 'ended':
    case 'failed': return { ...state, change: { kind: 'refused' } };
    default: return state;
  }
}
