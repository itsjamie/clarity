import { callState, callStatus, callTarget, inCall } from './call-state';
import type { VoiceRecovery } from './voice-recovery-machine';
import type { VoiceSession } from './voice-session-machine';

const target = { groupId: 'g', channelId: 'lounge' };
const inactive: VoiceRecovery = { kind: 'inactive' };
const clock = { wall: 0, monotonic: 0 };

describe('call state', () => {
  it('names one state for each voice session', () => {
    const states: [VoiceSession, string][] = [
      [{ kind: 'idle' }, 'none'],
      [{ kind: 'requesting', id: 1, attempt: 0, ...target }, 'joining'],
      [{ kind: 'waiting', id: 1, attempt: 1, ...target }, 'joining'],
      [{ kind: 'due', id: 1, attempt: 1, ...target }, 'joining'],
      [{ kind: 'connecting', id: 1, ...target }, 'joining'],
      [{ kind: 'connected', id: 1, ...target }, 'connected'],
      [{ kind: 'releasing', id: 1, reason: 'leave' }, 'leaving'],
      [{ kind: 'releasing', id: 1, reason: 'removed' }, 'failed'],
      [{ kind: 'failed', reason: 'full' }, 'failed'],
    ];
    for (const [voice, kind] of states) expect(callState(voice, inactive).kind).toBe(kind);
    expect(callState({ kind: 'connected', id: 1, ...target }, inactive)).toEqual({ kind: 'connected', ...target });
  });

  it('stays in reconnecting while recovery joins again', () => {
    for (const recovery of [{ kind: 'waiting', target, start: clock, attempt: 0, delay: 1500 },
      { kind: 'attempting', target, start: clock, attempt: 1 }] as const) {
      for (const voice of [{ kind: 'idle' }, { kind: 'requesting', id: 2, attempt: 0, ...target },
        { kind: 'releasing', id: 1, reason: 'lost' }, { kind: 'failed', reason: 'unavailable' }] as const) {
        expect(callState(voice, recovery)).toEqual({ kind: 'reconnecting', ...target });
      }
    }
  });

  it('is already joining while the join waits behind another command', () => {
    const next = { groupId: 'g', channelId: 'study' };
    expect(callState({ kind: 'idle' }, inactive, next)).toEqual({ kind: 'joining', ...next });
    expect(callState({ kind: 'connected', id: 1, ...target }, inactive, next)).toEqual({ kind: 'joining', ...next });
  });

  it('never says connected while the sound is interrupted', () => {
    const connected = { kind: 'connected', ...target } as const;
    expect(callStatus(connected, 'direct')).toBe('Connected');
    expect(callStatus(connected, 'interrupted')).toBe('Reconnecting…');
    expect(callStatus({ kind: 'reconnecting', ...target }, 'direct')).toBe('Reconnecting…');
    expect(callStatus({ kind: 'joining', ...target })).toBe('Joining…');
    expect(callStatus({ kind: 'leaving' })).toBe('Leaving…');
  });

  it('knows which channel the call is in', () => {
    const call = callState({ kind: 'connected', id: 1, ...target }, inactive);
    expect(callTarget(call)).toEqual(target);
    expect(inCall(call, target)).toBe(true);
    expect(inCall(call, { ...target, channelId: 'other' })).toBe(false);
    expect(callTarget({ kind: 'leaving' })).toBeUndefined();
    expect(inCall({ kind: 'none' }, target)).toBe(false);
  });
});
