import { voiceAvailable, voiceTransition as step, type VoiceSession } from './voice-session-machine';

const idle: VoiceSession = { kind: 'idle' };
const request = { kind: 'join', groupId: 'g', channelId: 'c', id: 1 } as const;
const pending = step(idle, request);
const connecting = step(pending, { kind: 'grant', id: 1 });
const connected = step(connecting, { kind: 'connected', id: 1 });
const denied = { kind: 'denied', id: 1, message: 'unavailable' } as const;

describe('voice grant lifetime', () => {
  it('requires enabled voice and the same group, channel and channel type on every roster', () => {
    const channel = { id: 'c', name: 'Hangout', kind: 'voice' as const };
    const group = { id: 'g', name: 'Group', members: [], bans: [], invites: [], showPresence: false,
      channels: [channel], voiceEnabled: true };
    expect(voiceAvailable([group], request)).toBe(true);
    expect(voiceAvailable([{ ...group, voiceEnabled: false }], request)).toBe(false);
    expect(voiceAvailable([{ ...group, voiceEnabled: undefined }], request)).toBe(false);
    expect(voiceAvailable([{ ...group, channels: [{ ...channel, kind: 'text' }] }], request)).toBe(false);
    expect(voiceAvailable([{ ...group, channels: [] }, { ...group, id: 'other' }], request)).toBe(false);
  });

  it('binds grants, readiness, failure and denial to the current request', () => {
    expect(pending.kind).toBe('requesting');
    expect(connecting.kind).toBe('connecting');
    expect(connected.kind).toBe('connected');
    const switched = step(connected, { ...request, id: 2, channelId: 'other' });
    expect(switched).toMatchObject({ kind: 'requesting', channelId: 'other' });
    expect(step(switched, { kind: 'grant', id: 1 })).toBe(switched);
    expect(step(switched, denied)).toBe(switched);
    const next = step(switched, { kind: 'grant', id: 2 });
    expect(step(next, { kind: 'connected', id: 1 })).toBe(next);
    expect(step(next, { kind: 'failure', id: 1 })).toBe(next);
    const failed = step(pending, denied);
    expect(failed).toEqual({ kind: 'failed', message: denied.message });
    expect(step(failed, request)).toEqual(pending);
    expect(step(failed, { kind: 'leave' })).toEqual(idle);
  });

  it('repeats a new join while the channel is busy, up to a limit', () => {
    const busy = { ...denied, busy: true };
    let state = pending;
    for (const attempt of [1, 2, 3]) {
      const waiting = step(state, busy);
      expect(waiting).toEqual({ kind: 'waiting', id: 1, groupId: 'g', channelId: 'c', attempt });
      expect(step(waiting, { kind: 'due', id: 2 })).toBe(waiting);
      const due = step(waiting, { kind: 'due', id: 1 });
      expect(due).toEqual({ ...waiting, kind: 'due' });
      for (const held of [waiting, due]) {
        expect(step(held, { kind: 'grant', id: 1 })).toBe(held);
        expect(step(held, { kind: 'leave' })).toEqual(idle);
        expect(step(held, { kind: 'disconnect' })).toEqual(idle);
        expect(step(held, { ...request, id: 9, channelId: 'other' })).toMatchObject({ kind: 'requesting', attempt: 0 });
      }
      state = step(due, request);
      expect(state).toMatchObject({ kind: 'requesting', attempt });
    }
    expect(step(state, busy)).toEqual({ kind: 'failed', message: denied.message });
    expect(step(state, { kind: 'grant', id: 1 })).toEqual(connecting);
    expect(step(idle, { kind: 'due', id: 1 })).toBe(idle);
  });

  it('reports a call whose recovery window ran out', () => {
    for (const state of [pending, connecting, connected]) {
      const expired = step(state, { kind: 'expired' });
      expect(expired).toEqual({ kind: 'releasing', id: 1, reason: 'failure' });
      expect(step(expired, { kind: 'grant', id: 1 })).toBe(expired);
      expect(step(expired, { kind: 'expired' })).toBe(expired);
      expect(step(expired, denied).kind).toBe('failed');
      expect(step(expired, { kind: 'released' }).kind).toBe('failed');
    }
    const waiting = step(pending, { ...denied, busy: true });
    for (const state of [idle, waiting, step(waiting, { kind: 'due', id: 1 })]) {
      expect(step(state, { kind: 'expired' }).kind).toBe('failed');
    }
    const failed = step(pending, denied);
    expect(step(failed, { kind: 'expired' })).toBe(failed);
  });

  it('cancels an outstanding grant without opening media', () => {
    const cancelled = step(pending, { kind: 'leave' });
    expect(cancelled.kind).toBe('releasing');
    expect(step(cancelled, request)).toBe(cancelled);
    expect(step(cancelled, { kind: 'grant', id: 1 })).toBe(cancelled);
    expect(step(cancelled, { kind: 'leave' })).toBe(cancelled);
    expect(step(cancelled, { ...denied, id: 2 })).toBe(cancelled);
    expect(step(cancelled, denied)).toEqual(idle);
    expect(step(cancelled, { kind: 'released' })).toEqual(idle);
    expect(step(connected, { kind: 'released' })).toBe(connected);
  });

  it('releases on leave or failure and retires all callbacks on socket loss', () => {
    for (const state of [connecting, connected]) {
      const leaving = step(state, { kind: 'leave' });
      expect(step(leaving, { kind: 'released' })).toEqual(idle);
      const failing = step(state, { kind: 'failure', id: 1 });
      expect(step(failing, { kind: 'released' }).kind).toBe('failed');
      for (const prior of [pending, state, leaving, failing]) {
        const retired = step(prior, { kind: 'disconnect' });
        expect(retired).toEqual(idle);
        expect(step(retired, { kind: 'connected', id: 1 })).toBe(retired);
      }
    }
  });
});
