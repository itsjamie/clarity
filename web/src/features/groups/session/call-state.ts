import type { VoicePath } from '@/features/voice/voice-path';
import type { VoiceRecovery } from './voice-recovery-machine';
import type { CallEnd, VoiceSession, VoiceTarget } from './voice-session-machine';

/** The one answer to "am I in a call?", derived from the voice session and its
 * recovery on every read. Everything that shows or asks about the call uses
 * this, so two indicators cannot disagree. A join that still waits for its turn
 * comes first, because it is where the user is going. Then recovery, because the
 * voice session under it goes through idle and joining again. Failed keeps the
 * reason until the next join or until it is dismissed, and holds no call. It
 * shows at once, although the server may still wait for the seat. */
export type Call =
  | { kind: 'none' }
  | ({ kind: 'joining' | 'connected' | 'reconnecting' } & VoiceTarget)
  | { kind: 'leaving' }
  | { kind: 'failed'; reason: CallEnd };

export function callState(voice: VoiceSession, recovery: VoiceRecovery, waiting?: VoiceTarget): Call {
  if (waiting) return { kind: 'joining', groupId: waiting.groupId, channelId: waiting.channelId };
  if (recovery.kind !== 'inactive') return { kind: 'reconnecting', ...recovery.target };
  switch (voice.kind) {
    case 'idle': return { kind: 'none' };
    case 'failed': return voice;
    case 'releasing': return voice.reason === 'leave' ? { kind: 'leaving' } : { kind: 'failed', reason: voice.reason };
    case 'connected': return { kind: 'connected', groupId: voice.groupId, channelId: voice.channelId };
    default: return { kind: 'joining', groupId: voice.groupId, channelId: voice.channelId };
  }
}

/** The channel of the call, while there is one. */
export function callTarget(call: Call): VoiceTarget | undefined {
  return 'channelId' in call ? { groupId: call.groupId, channelId: call.channelId } : undefined;
}

export function inCall(call: Call, target: VoiceTarget) {
  return 'channelId' in call && call.groupId === target.groupId && call.channelId === target.channelId;
}

const words = { joining: 'Joining…', reconnecting: 'Reconnecting…', leaving: 'Leaving…', none: '', failed: '' } as const;

/** The call in one word, the same wherever it shows. Media that stopped flowing
 * is reconnecting too, although the call itself still holds. */
export function callStatus(call: Call, path?: VoicePath) {
  if (call.kind !== 'connected') return words[call.kind];
  return path === 'interrupted' ? words.reconnecting : 'Connected';
}
