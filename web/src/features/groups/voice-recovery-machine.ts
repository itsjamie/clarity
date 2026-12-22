import type { VoiceTarget } from './voice-session-machine';

type Clock = { wall: number; monotonic: number };
type Window = { target: VoiceTarget; start: Clock; attempt: number };

/**
 * Inactive has no retry intent. Only loss of an established call starts
 * waiting. A due timer begins one attempt (authenticate if needed, list,
 * request a fresh grant, connect). Transient failures return to waiting,
 * retaining the original deadline. A connected call, denial, cancellation
 * or expiry clears the target. Callers compare object identity on every
 * timer and check expiry again before accepting asynchronous completions.
 */
export type VoiceRecovery =
  | { kind: 'inactive' }
  | ({ kind: 'waiting'; delay: number } & Window)
  | ({ kind: 'attempting' } & Window);

export type RecoveryEvent =
  | { kind: 'interrupted'; target: VoiceTarget; now: Clock }
  | { kind: 'retry' | 'transient'; now: Clock }
  | { kind: 'stop' };

const inactive = { kind: 'inactive' } as const;

export function remaining(state: Exclude<VoiceRecovery, typeof inactive>, now: Clock) {
  return Math.max(0, 60_000 - Math.max(0, now.wall - state.start.wall, now.monotonic - state.start.monotonic));
}

export function recover(state: VoiceRecovery, event: RecoveryEvent): VoiceRecovery {
  if (event.kind === 'stop') return inactive;
  if (state.kind === 'inactive') {
    return event.kind === 'interrupted'
      ? { kind: 'waiting', target: { groupId: event.target.groupId, channelId: event.target.channelId },
          start: event.now, attempt: 0, delay: 1500 }
      : state;
  }
  const budget = remaining(state, event.now);
  if (!budget) return inactive;
  const { target, start, attempt } = state;
  if (state.kind === 'waiting' && event.kind === 'retry') {
    return { kind: 'attempting', target, start, attempt: attempt + 1 };
  }
  if (state.kind === 'attempting' && event.kind === 'transient') {
    return { kind: 'waiting', target, start, attempt, delay: Math.min(1500 * 2 ** attempt, 10_000, budget) };
  }
  return state;
}
