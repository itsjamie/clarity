import type { GroupSnapshot } from '@/generated/protocol';

export interface VoiceTarget {
  groupId: string;
  channelId: string;
}

/** Every authoritative roster must still contain the exact voice target,
 * even while a command owns the socket or a recovery timer is armed. */
export function voiceAvailable(groups: GroupSnapshot[], target: VoiceTarget) {
  return groups.some(group => group.id === target.groupId && group.voiceEnabled &&
    group.channels.some(channel => channel.kind === 'voice' && channel.id === target.channelId));
}

/** Why a call is over that the user did not leave. Refused and notConnected are
 * calls that never began, removed and lost ones that had. Outdated is a page that
 * was open while the server was updated. ForwardingRequired is a server
 * without peer support when forwarding has not been selected. */
export type CallEnd = 'full' | 'otherDevice' | 'tooManyTries' | 'unavailable' | 'refused' | 'notConnected' | 'lost' | 'removed' | 'outdated' | 'forwardingRequired';

/**
 * Join/switch requests a new grant. The group request id identifies the media
 * instance too. A matching grant starts connecting, media readiness connects.
 * Leave (including cancellation), media failure or lost access stops audio
 * immediately, including access loss during a pending request. Releasing
 * ignores restored access and late grants, waiting for the command slot before returning
 * to idle or failed. A denied request needs no release. Disconnect ends an
 * established call in idle, where recovery takes over, and any other in failed
 * unless the user was already leaving. It keeps an earlier failure.
 * Revoked is lost access, which releases like a failure. Often the media stops
 * just before the news arrives, so it replaces any earlier reason but the user's
 * own leave. Leaving a call that is already being released drops the reason.
 * A failure that names its reason keeps it, because another try ends the same way.
 * Retired media callbacks and grants have no authority.
 * The server refuses a channel for a moment while it evicts someone who just
 * left. A busy denial of a new join enters waiting, then due once its timer
 * fires, and the next free command slot repeats the request. Each repeat
 * counts an attempt. After the last delay the denial is final. Waiting and
 * due hold no grant, so leave returns straight to idle. The timer and request
 * carry the denied request id, and a join elsewhere starts a fresh count.
 * Expired is the end of the recovery window while the group session lives.
 * It releases a held or requested grant and always reports the lost call,
 * whatever the last attempt ran into. Tokens never belong to state.
 */
export type VoiceSession =
  | { kind: 'idle' }
  | ({ kind: 'requesting' | 'waiting' | 'due'; id: number; attempt: number } & VoiceTarget)
  | ({ kind: 'connecting' | 'connected'; id: number } & VoiceTarget)
  | { kind: 'releasing'; id: number; reason: 'leave' | CallEnd }
  | { kind: 'failed'; reason: CallEnd };

export type VoiceEvent =
  | ({ kind: 'join'; id: number } & VoiceTarget)
  | { kind: 'grant' | 'connected'; id: number }
  | { kind: 'failure'; id: number; reason?: 'outdated' | 'forwardingRequired' }
  | { kind: 'denied'; id: number; reason: CallEnd; busy?: boolean }
  | { kind: 'revoked'; reason: CallEnd }
  | { kind: 'due'; id: number }
  | { kind: 'leave' | 'released' | 'disconnect' | 'expired' };

/** Three seconds in total. The server settles an eviction in about one. */
export const joinDelays = [500, 1000, 1500] as const;

function over(reason: 'leave' | CallEnd): VoiceSession {
  return reason === 'leave' ? { kind: 'idle' } : { kind: 'failed', reason };
}

/** Ends the call against the user's will. A seat or a request that is still out
 * goes back to the server first. */
function end(state: VoiceSession, reason: CallEnd): VoiceSession {
  if (state.kind === 'releasing') return state.reason === 'leave' ? state : { ...state, reason };
  return state.kind === 'requesting' || state.kind === 'connecting' || state.kind === 'connected'
    ? { kind: 'releasing', id: state.id, reason } : over(reason);
}

export function voiceTransition(state: VoiceSession, event: VoiceEvent): VoiceSession {
  switch (event.kind) {
    case 'join':
      if (state.kind === 'releasing') return state;
      return { ...event, kind: 'requesting', attempt: state.kind === 'due' &&
        state.groupId === event.groupId && state.channelId === event.channelId ? state.attempt : 0 };
    case 'grant':
      return state.kind === 'requesting' && state.id === event.id
        ? { kind: 'connecting', id: state.id, groupId: state.groupId, channelId: state.channelId } : state;
    case 'denied':
      if (state.kind === 'releasing' && state.id === event.id) return over(state.reason);
      if (state.kind !== 'requesting' || state.id !== event.id) return state;
      return event.busy && state.attempt < joinDelays.length
        ? { ...state, kind: 'waiting', attempt: state.attempt + 1 } : over(event.reason);
    case 'due':
      return state.kind === 'waiting' && state.id === event.id ? { ...state, kind: 'due' } : state;
    case 'connected':
      return state.kind === 'connecting' && state.id === event.id ? { ...state, kind: 'connected' } : state;
    case 'failure':
      return (state.kind === 'connecting' || state.kind === 'connected') && state.id === event.id
        ? end(state, event.reason ?? (state.kind === 'connected' ? 'lost' : 'notConnected')) : state;
    case 'leave':
      if (state.kind === 'releasing') return state.reason === 'leave' ? state : { ...state, reason: 'leave' };
      if (state.kind === 'waiting' || state.kind === 'due') return { kind: 'idle' };
      return 'channelId' in state ? { kind: 'releasing', id: state.id, reason: 'leave' } : { kind: 'idle' };
    case 'released':
      return state.kind === 'releasing' ? over(state.reason) : state;
    case 'expired':
      return end(state, 'lost');
    case 'revoked':
      return end(state, event.reason);
    case 'disconnect':
      if (state.kind === 'failed') return state;
      if (state.kind === 'releasing') return over(state.reason);
      return over('channelId' in state && state.kind !== 'connected' ? 'notConnected' : 'leave');
  }
}
