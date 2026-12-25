import type { StageMessageText } from '@/components/room/stage-message';
import type { IconName } from '@/components/ui/icon';
import type { RoomAccessPolicy } from '@/generated/protocol';
import { sharedSource } from '@/lib/media/source-name';
import type { SignalingState } from '@/lib/signaling/signaling-client';

import type { Capture, EndReason, Resting } from '../session/capture-machine';
import type { PresenterConnection, RejectionReason } from '../session/connection-machine';
import type { PresenterSessionState } from '../session/presenter-session';
import { isReached } from './viewer-connection';

/** What a button on the stage does. */
export type PresenterActionKind =
  | 'share'
  | 'resume'
  | 'copy-invite'
  /** Connect again after giving up. */
  | 'retry'
  /** Take the room back from another tab. */
  | 'take-back'
  | 'reload'
  /** Go where the presenter came from. */
  | 'leave';

export interface PresenterMessage extends StageMessageText {
  /** The main one first. */
  actions: readonly PresenterActionKind[];
}

/**
 * Everything the presenter's page says about sharing, worked out in one place. The header, the
 * stage and the bar come from the same answer, so they cannot disagree.
 */
export type PresenterView =
  /** The room is over or out of reach for good. There is nothing here but the message. */
  | { kind: 'away'; message: PresenterMessage }
  /** The room is open and nothing is shared. `phrase` is what the header says about that. */
  | { kind: 'message'; phrase: string | null; message: PresenterMessage }
  /** The screen is shared. `live`: as far as anyone knows, whoever watches can see it. */
  | { kind: 'picture'; phrase: string; live: boolean };

interface PresenterFacts {
  capture: Capture;
  connection: PresenterConnection;
  signaling: SignalingState;
  /** Whether the first viewer has just seen the picture. */
  receipt: PresenterSessionState['receipt'];
  statuses: PresenterSessionState['peerStatuses'];
  policy: RoomAccessPolicy | null;
  /** This browser can share a screen at all. */
  canShare: boolean;
}

export const SERVER_LOST = 'Can’t reach the server. Trying again…';

export function presenterView(facts: PresenterFacts): PresenterView {
  const { capture, connection, receipt, statuses, signaling, policy, canShare } = facts;
  if (capture.kind === 'ended') return { kind: 'away', message: ending(capture.reason) };
  if (connection.kind === 'rejected') return { kind: 'away', message: rejection(connection.reason) };
  switch (capture.kind) {
    case 'live': {
      const label = capture.stream.getVideoTracks()[0]?.label ?? '';
      return {
        kind: 'picture',
        phrase: receipt.kind === 'received' && isReached(statuses[receipt.peerId])
          ? `${receipt.name} is watching`
          : sharedSource(capture.settings.displaySurface, label).sharing,
        live: connection.kind === 'connected',
      };
    }
    case 'acquiring':
      return { kind: 'message', phrase: 'Choosing a screen…', message: CHOOSING };
    case 'suspending':
      // This takes a moment at most, so the stage already says what comes next.
      return {
        kind: 'message',
        phrase: capture.target.kind === 'paused' ? 'Pausing…' : 'Stopping…',
        message: restingMessage(capture.target, policy, canShare),
      };
    case 'paused':
      return { kind: 'message', phrase: 'Paused', message: restingMessage(capture, policy, canShare) };
    case 'idle':
      return connection.kind === 'connecting'
        ? { kind: 'message', phrase: null, message: opening(signaling) }
        : { kind: 'message', phrase: 'Not sharing', message: restingMessage(capture, policy, canShare) };
  }
}

/** What the others hear of it right now. Missing: they should, but the source brings no sound. */
export type SharedSound = 'on' | 'off' | 'missing';

export function sharedSound(capture: Capture, wanted: boolean): SharedSound {
  if (capture.kind !== 'live' || !wanted) return 'off';
  return capture.settings.hasAudio ? 'on' : 'missing';
}

/** Who can watch, in one sentence. */
export function audience(policy: RoomAccessPolicy | null): string | null {
  return policy && AUDIENCES[policy];
}

/** The same at a glance, for the header. */
export const ACCESS: Record<RoomAccessPolicy, { icon: IconName; words: string }> = {
  public: { icon: 'link', words: 'Anyone with the link' },
  approvalRequired: { icon: 'shield', words: 'You let people in' },
  friendsOnly: { icon: 'lock', words: 'Friends only' },
};

/** How much of the viewer limit is used. */
export function places(taken: number, limit: number): string {
  if (taken > limit) return `${taken} are here and can stay. Nobody else gets in.`;
  return `${taken} of ${limit} ${limit === 1 ? 'place' : 'places'} taken.`;
}

/** What goes out to everyone together. `undefined` while someone watches and nothing is measured. */
export function uploadBitrate(statuses: PresenterSessionState['peerStatuses']): number | undefined {
  const rates = Object.values(statuses).map((viewer) => viewer.metrics?.bitrate);
  const measured = rates.filter((rate) => rate !== undefined);
  if (rates.length > 0 && measured.length === 0) return undefined;
  return measured.reduce((sum, rate) => sum + rate, 0);
}

const AUDIENCES: Record<RoomAccessPolicy, string> = {
  public: 'Anyone with the link can watch.',
  approvalRequired: 'Only people you let in can watch.',
  friendsOnly: 'Only the friends you invited can watch.',
};

const CHOOSING: PresenterMessage = {
  icon: 'share-screen', title: 'Choose what to share', text: 'Pick a screen, window or tab in the browser.',
  busy: true, actions: [],
};

function ending(reason: EndReason): PresenterMessage {
  return {
    ...(reason === 'expired'
      ? { icon: 'clock', title: 'This room’s time is up' }
      : { icon: 'leave', title: 'This room has ended' }),
    text: 'Everyone was disconnected and the link no longer works.', busy: false, actions: ['leave'],
  };
}

function opening(signaling: SignalingState): PresenterMessage {
  return {
    icon: 'share-screen', title: 'Opening your room…', text: signaling === 'reconnecting' ? SERVER_LOST : null,
    busy: true, actions: [],
  };
}

function restingMessage(resting: Resting, policy: RoomAccessPolicy | null, canShare: boolean): PresenterMessage {
  if (!canShare) {
    return {
      icon: 'share-screen', title: 'This browser can’t share a screen',
      text: 'Open a room in Chrome, Edge or Firefox on a computer.', busy: false, actions: ['leave'],
    };
  }
  if (resting.kind === 'idle') {
    return {
      icon: 'share-screen', title: 'Share your screen', text: audience(policy),
      busy: false, actions: ['share', 'copy-invite'],
    };
  }
  return {
    icon: 'pause', title: 'Sharing is paused',
    text: resting.by === 'you'
      ? 'Nobody sees your screen until you resume.'
      : 'What you shared was closed, or the browser stopped it.',
    busy: false, actions: ['resume'],
  };
}

function rejection(reason: RejectionReason): PresenterMessage {
  const failed = { icon: 'warning', busy: false } as const;
  switch (reason) {
    case 'lost':
      return {
        ...failed, title: 'Connection lost', text: 'Check your internet connection, then try again.',
        actions: ['retry', 'leave'],
      };
    case 'replaced':
      return {
        ...failed, icon: 'share-screen', title: 'Your room moved to another tab',
        text: 'Only one tab can have it at a time.', actions: ['take-back', 'leave'],
      };
    case 'rate_limited':
      return { ...failed, title: 'Too many tries', text: 'Wait a minute, then try again.', actions: ['retry', 'leave'] };
    case 'unsupported_protocol_version':
      return {
        ...failed, title: 'This page is out of date', text: 'Reload it to go on.', actions: ['reload', 'leave'],
      };
    case 'authentication_failed':
    case 'room_not_found':
    case 'room_closed':
    case 'room_expired':
      return {
        ...failed, icon: 'leave', title: 'This room is no longer open', text: 'Open a new one to share your screen.',
        actions: ['leave'],
      };
    default:
      return {
        ...failed, title: 'Couldn’t open your room', text: 'Something went wrong on the way in.',
        actions: ['retry', 'leave'],
      };
  }
}
