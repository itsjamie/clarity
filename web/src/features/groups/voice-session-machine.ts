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
 * Tokens never belong to state.
 */
export type VoiceSession =
  | { kind: 'idle' }
  | ({ kind: 'requesting' | 'connecting' | 'connected'; id: number } & VoiceTarget)
  | { kind: 'releasing'; id: number; reason: 'leave' | 'failure' }
  | { kind: 'failed'; message: string };

export type VoiceEvent =
  | ({ kind: 'join'; id: number } & VoiceTarget)
  | { kind: 'grant' | 'connected' | 'failure'; id: number }
  | { kind: 'denied'; id: number; message: string }
  | { kind: 'leave' | 'released' | 'disconnect' };

export function voiceTransition(state: VoiceSession, event: VoiceEvent): VoiceSession {
  switch (event.kind) {
    case 'join':
      return state.kind === 'releasing' ? state : { ...event, kind: 'requesting' };
    case 'grant':
      return state.kind === 'requesting' && state.id === event.id ? { ...state, kind: 'connecting' } : state;
    case 'denied':
      if (state.kind === 'releasing' && state.id === event.id) return { kind: 'idle' };
      return state.kind === 'requesting' && state.id === event.id ? { kind: 'failed', message: event.message } : state;
    case 'connected':
      return state.kind === 'connecting' && state.id === event.id ? { ...state, kind: 'connected' } : state;
    case 'failure':
      return (state.kind === 'connecting' || state.kind === 'connected') && state.id === event.id
        ? { kind: 'releasing', id: state.id, reason: 'failure' } : state;
    case 'leave':
      if (state.kind === 'releasing') return state;
      return 'channelId' in state ? { kind: 'releasing', id: state.id, reason: 'leave' } : { kind: 'idle' };
    case 'released':
      if (state.kind !== 'releasing') return state;
      return state.reason === 'failure'
        ? { kind: 'failed', message: 'Voice disconnected. Check your connection and join again.' }
        : { kind: 'idle' };
    case 'disconnect':
      return { kind: 'idle' };
  }
}
