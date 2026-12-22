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

/**
 * Join/switch requests a new grant. The group request id identifies the media
 * instance too. A matching grant starts connecting, media readiness connects.
 * Leave (including cancellation), media failure or lost access stops audio
 * immediately, including access loss during a pending request. Releasing
 * ignores restored access and late grants, waiting for the command slot before returning
 * to idle or failed. A denied request needs no release. Disconnect ends the
 * session in idle. Retired media callbacks and grants have no authority.
 * The server refuses a channel for a moment while it evicts someone who just
 * left. A busy denial of a new join enters waiting, then due once its timer
 * fires, and the next free command slot repeats the request. Each repeat
 * counts an attempt. After the last delay the denial is final. Waiting and
 * due hold no grant, so leave returns straight to idle. The timer and request
 * carry the denied request id, and a join elsewhere starts a fresh count.
 * Expired is the end of the recovery window while the group session lives.
 * It releases a held or requested grant and always reports the lost call.
 * Tokens never belong to state.
 */
export type VoiceSession =
  | { kind: 'idle' }
  | ({ kind: 'requesting' | 'waiting' | 'due'; id: number; attempt: number } & VoiceTarget)
  | ({ kind: 'connecting' | 'connected'; id: number } & VoiceTarget)
  | { kind: 'releasing'; id: number; reason: 'leave' | 'failure' }
  | { kind: 'failed'; message: string };

export type VoiceEvent =
  | ({ kind: 'join'; id: number } & VoiceTarget)
  | { kind: 'grant' | 'connected' | 'failure'; id: number }
  | { kind: 'denied'; id: number; message: string; busy?: boolean }
  | { kind: 'due'; id: number }
  | { kind: 'leave' | 'released' | 'disconnect' | 'expired' };

/** Three seconds in total. The server settles an eviction in about one. */
export const joinDelays = [500, 1000, 1500] as const;

const lost = { kind: 'failed', message: 'Voice disconnected. Check your connection and join again.' } as const;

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
      if (state.kind === 'releasing' && state.id === event.id) return state.reason === 'failure' ? lost : { kind: 'idle' };
      if (state.kind !== 'requesting' || state.id !== event.id) return state;
      return event.busy && state.attempt < joinDelays.length
        ? { ...state, kind: 'waiting', attempt: state.attempt + 1 } : { kind: 'failed', message: event.message };
    case 'due':
      return state.kind === 'waiting' && state.id === event.id ? { ...state, kind: 'due' } : state;
    case 'connected':
      return state.kind === 'connecting' && state.id === event.id ? { ...state, kind: 'connected' } : state;
    case 'failure':
      return (state.kind === 'connecting' || state.kind === 'connected') && state.id === event.id
        ? { kind: 'releasing', id: state.id, reason: 'failure' } : state;
    case 'leave':
      if (state.kind === 'releasing') return state;
      if (state.kind === 'waiting' || state.kind === 'due') return { kind: 'idle' };
      return 'channelId' in state ? { kind: 'releasing', id: state.id, reason: 'leave' } : { kind: 'idle' };
    case 'released':
      if (state.kind !== 'releasing') return state;
      return state.reason === 'failure'
        ? lost : { kind: 'idle' };
    case 'expired':
      if (state.kind === 'releasing' || state.kind === 'failed') return state;
      return state.kind === 'requesting' || state.kind === 'connecting' || state.kind === 'connected'
        ? { kind: 'releasing', id: state.id, reason: 'failure' } : lost;
    case 'disconnect':
      return { kind: 'idle' };
  }
}
