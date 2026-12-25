import type { IconName } from '@/components/ui/icon';
import type { ViewerEndReason, ViewerFailure, ViewerPhase } from '../session/viewer-machine';
import type { Picture } from './picture-machine';

/** What pressing the button of a stage message does. */
export type StageActionKind =
  /** Give up on joining. */
  | 'cancel'
  /** Start the picture; the press is what the browser was waiting for. */
  | 'watch'
  /** Ask the presenter's side for a fresh connection now. */
  | 'reconnect'
  /** Knock again, with the same link and name. */
  | 'rejoin'
  | 'reload'
  | 'set-up'
  | 'copy-friend-code';

/** What the stage says while there is no picture: where things stand, and the one thing to do. */
export interface StageMessage {
  icon: IconName;
  title: string;
  text: string | null;
  /** Something is under way and ends by itself. */
  busy: boolean;
  action: { kind: StageActionKind; label: string } | null;
}

/**
 * Everything the viewer's page says about the room, worked out in one place. `live`, the message on
 * the stage and the warning over the picture come from the same answer, so they cannot disagree.
 */
export type ViewerView =
  /** Not in yet, and asking for a name. */
  | { kind: 'form' }
  /** `inside`: this viewer is in the room, so its chat and its controls are there as well. */
  | { kind: 'message'; inside: boolean; message: StageMessage }
  /** The picture moves. `trouble` says what is wrong all the same. */
  | { kind: 'picture'; trouble: string | null };

const SERVER_LOST = 'Can’t reach the server. Trying again…';

export function viewerView(phase: ViewerPhase, picture: Picture['kind'], host: string | null): ViewerView {
  switch (phase.kind) {
    case 'idle':
      return { kind: 'form' };
    case 'joining':
      return outside({
        icon: 'share-screen', title: 'Joining the room…', text: phase.retrying ? SERVER_LOST : null,
        busy: true, action: CANCEL,
      });
    case 'pending':
      return outside({
        icon: 'person', title: 'Waiting to be let in',
        text: phase.reconnecting ? SERVER_LOST : `${host ?? 'The presenter'} has your request.`,
        busy: true, action: CANCEL,
      });
    case 'admitted':
      return insideView(phase, picture, host);
    case 'ended':
      return outside(phase.reason === 'failed' ? failureMessage(phase.failure) : endMessage(phase.reason, host));
  }
}

/** The picture moves and nothing is wrong. The only thing "LIVE" may stand for. */
export function isLive(view: ViewerView): boolean {
  return view.kind === 'picture' && view.trouble === null;
}

const CANCEL = { kind: 'cancel', label: 'Cancel' } as const;

function insideView(
  phase: Extract<ViewerPhase, { kind: 'admitted' }>, picture: Picture['kind'], host: string | null,
): ViewerView {
  if (phase.sharing === 'live' && phase.media === 'connected' && picture === 'showing') {
    return { kind: 'picture', trouble: troubleOver(phase, host) };
  }
  const message = waitingMessage(phase, picture, host);
  // Only a press on this page helps while the server is out of reach.
  return phase.reconnecting && message.action?.kind !== 'watch'
    ? { kind: 'message', inside: true, message: { ...message, text: SERVER_LOST, action: null } }
    : { kind: 'message', inside: true, message };
}

function troubleOver(phase: Extract<ViewerPhase, { kind: 'admitted' }>, host: string | null): string | null {
  if (phase.reconnecting) return `${SERVER_LOST} You can keep watching.`;
  if (phase.presenter === 'offline') return `${host ?? 'The presenter'} is reconnecting. You can keep watching.`;
  return null;
}

/** The headline of the stage while nothing is shared. */
export function quietTitle(phase: Extract<ViewerPhase, { kind: 'admitted' }>, host: string | null): string {
  return waitingMessage(phase, 'waiting', host).title;
}

/** Why nothing moves, the reason that explains the others first. */
function waitingMessage(
  phase: Extract<ViewerPhase, { kind: 'admitted' }>, picture: Picture['kind'], host: string | null,
): StageMessage {
  const who = host ?? 'the presenter';
  const Who = host ?? 'The presenter';
  if (phase.presenter === 'offline') {
    return {
      icon: 'clock', title: `${Who} is away`, text: 'The room stays open for a moment in case they come back.',
      busy: false, action: null,
    };
  }
  if (phase.media === 'recovering') {
    return {
      icon: 'refresh', title: 'Reconnecting…', text: `The connection to ${who} was lost.`,
      busy: true, action: { kind: 'reconnect', label: 'Try again' },
    };
  }
  switch (phase.sharing) {
    case 'idle':
      return {
        icon: 'share-screen', title: `Waiting for ${who} to share`, text: 'You’re in. The screen appears here by itself.',
        busy: false, action: null,
      };
    case 'paused':
      return {
        icon: 'pause', title: 'Sharing is paused', text: `The screen comes back when ${who} resumes.`,
        busy: false, action: null,
      };
    case 'live':
      return picture === 'held'
        ? {
            icon: 'play', title: `${Who} is sharing`, text: 'This browser starts video only after a press.',
            busy: false, action: { kind: 'watch', label: 'Watch' },
          }
        : { icon: 'share-screen', title: 'Waiting for the picture…', text: null, busy: true, action: null };
  }
}

function endMessage(reason: ViewerEndReason, host: string | null): StageMessage {
  const ended = { icon: 'leave', busy: false, action: null } as const;
  const Who = host ?? 'The presenter';
  switch (reason) {
    case 'rejected':
      return { ...ended, title: 'You weren’t let in', text: `${Who} declined your request.` };
    case 'request-expired':
      return {
        ...ended, icon: 'clock', title: 'Nobody answered', text: 'You can ask to join again.',
        action: { kind: 'rejoin', label: 'Ask again' },
      };
    case 'kicked':
      return { ...ended, title: 'You were removed', text: `${Who} removed you from this room.` };
    case 'room-ended':
      return { ...ended, title: 'This room has ended', text: 'The link no longer works.' };
    case 'room-expired':
      return { ...ended, icon: 'clock', title: 'This room’s time is up', text: 'Ask for a new link to keep watching.' };
  }
}

function failureMessage(failure: ViewerFailure): StageMessage {
  const failed = { icon: 'warning', busy: false, action: null } as const;
  const again = { kind: 'rejoin', label: 'Try again' } as const;
  switch (failure) {
    case 'lost':
      return { ...failed, title: 'Connection lost', text: 'Check your internet connection, then try again.', action: again };
    case 'unsupported':
      return {
        ...failed, title: 'This browser can’t show the screen',
        text: 'Open the link in Chrome, Edge, Firefox or Safari.',
      };
    case 'friends-only':
      return {
        ...failed, icon: 'lock', title: 'This room is for friends',
        text: 'Set up Clarity Share, then send your friend code to the person who shared the link.',
        action: { kind: 'set-up', label: 'Set up Clarity Share' },
      };
    case 'not-on-list':
      return {
        ...failed, icon: 'lock', title: 'This room is for friends',
        text: 'Send your friend code to the person who shared the link, then ask for a new link.',
        action: { kind: 'copy-friend-code', label: 'Copy friend code' },
      };
    case 'room_full':
      return { ...failed, icon: 'people', title: 'This room is full', text: 'Try again when someone leaves.', action: again };
    case 'pending_viewer_limit_reached':
      return {
        ...failed, icon: 'people', title: 'Too many people are waiting', text: 'Try again in a moment.', action: again,
      };
    case 'rate_limited':
      return { ...failed, title: 'Too many tries', text: 'Wait a minute, then try again.', action: again };
    case 'unsupported_protocol_version':
      return {
        ...failed, title: 'This page is out of date', text: 'Reload it to join.',
        action: { kind: 'reload', label: 'Reload page' },
      };
    case 'authentication_failed':
    case 'room_not_found':
      return {
        ...failed, icon: 'link', title: 'This link doesn’t work',
        text: 'The room may be over, or part of the link is missing. Ask for a new one.',
      };
    default:
      return { ...failed, title: 'Couldn’t join the room', text: 'Something went wrong on the way in.', action: again };
  }
}

function outside(message: StageMessage): ViewerView {
  return { kind: 'message', inside: false, message };
}
