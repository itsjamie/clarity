import { describe, expect, it } from 'vitest';
import { transition, type VoiceEvent, type VoiceState } from './voice-machine';

const idle: VoiceState = { kind: 'idle' };
const session = Symbol();
const joining = transition(idle, { kind: 'join', session });
function connected(state: VoiceState) {
  if (state.kind !== 'connected') throw Error('expected connected');
  return state;
}
const muted = connected(transition(joining, { kind: 'connected', session }));
const step = (state: VoiceState, event: VoiceEvent) => connected(transition(state, event));
const ptt = step(muted, { kind: 'mode', mode: 'ptt' });
const pending = step(muted, { kind: 'unmute' });
const held = step(ptt, { kind: 'down' });
const grant = (state: typeof muted) => step(state, { kind: 'granted', mic: state.mic });
const open = grant(pending);
const talking = grant(held);

describe('voice session', () => {
  it('hiding retires pending grants and PTT without interrupting an established manual call', () => {
    for (const state of [pending, held, talking]) {
      const hidden = step(state, { kind: 'hidden' });
      expect(hidden.mic).toEqual({ kind: 'muted', mode: state.mic.mode });
      expect(step(hidden, { kind: 'granted', mic: state.mic })).toBe(hidden);
    }
    for (const state of [muted, ptt, open, step(open, { kind: 'deafen' })]) {
      expect(step(state, { kind: 'hidden' })).toBe(state);
    }
  });

  it('restores deafen and push to talk with no outstanding press', () => {
    const restored = step(joining, { kind: 'connected', session, initial: { kind: 'deafened', mode: 'ptt' } });
    expect(step(restored, { kind: 'down' })).toBe(restored);
    expect(step(restored, { kind: 'undeafen' }).mic).toEqual({ kind: 'muted', mode: 'ptt' });
  });

  it('only joins explicitly and rejects stale connection events', () => {
    expect(joining.kind).toBe('joining');
    expect(transition(idle, { kind: 'connected', session })).toBe(idle);
    expect(transition(joining, { kind: 'unmute' })).toBe(joining);
    expect(transition(joining, { kind: 'connected', session: Symbol() })).toBe(joining);
    expect(transition(open, { kind: 'failed', session: Symbol() })).toBe(open);
    expect(transition(open, { kind: 'connected', session })).toBe(open);
    expect(muted.mic).toEqual({ kind: 'muted', mode: 'manual' });
  });

  it.each([joining, muted, open])('disconnect is terminal and leave resets', (state) => {
    const failed = transition(state, { kind: 'failed', session });
    expect(failed.kind).toBe('failed');
    expect(transition(failed, { kind: 'connected', session })).toBe(failed);
    expect(transition(failed, { kind: 'join', session })).toEqual(joining);
    expect(transition(state, { kind: 'leave' })).toEqual(idle);
  });

  it('manual mode ignores shortcuts and mutes synchronously', () => {
    expect(step(muted, { kind: 'down' })).toBe(muted);
    expect(pending.mic.kind).toBe('requesting');
    expect(open.mic.kind).toBe('open');
    expect(step(open, { kind: 'up' })).toBe(open);
    expect(step(open, { kind: 'mute' })).toEqual(muted);
    expect(step(open, { kind: 'mode', mode: 'ptt' })).toEqual(ptt);
  });

  it('PTT only opens while held and changing mode always closes it', () => {
    expect(step(ptt, { kind: 'unmute' })).toBe(ptt);
    expect(step(held, { kind: 'down' })).toBe(held);
    expect(talking.mic.kind).toBe('open');
    expect(step(talking, { kind: 'up' })).toEqual(ptt);
    expect(step(talking, { kind: 'mode', mode: 'manual' })).toEqual(muted);
    expect(step(talking, { kind: 'mode', mode: 'ptt' })).toBe(talking);
  });

  it('ignores late permission and device loss from a previous press', () => {
    const cancelled = step(held, { kind: 'up' });
    const retry = step(cancelled, { kind: 'down' });
    expect(step(retry, { kind: 'granted', mic: held.mic })).toBe(retry);
    expect(step(retry, { kind: 'lost', mic: held.mic, reason: 'denied' })).toBe(retry);
    expect(step(retry, { kind: 'lost', mic: retry.mic, reason: 'denied' }).mic)
      .toEqual({ kind: 'unavailable', mode: 'ptt', reason: 'denied' });
    expect(step(open, { kind: 'lost', mic: open.mic, reason: 'ended' }).mic)
      .toEqual({ kind: 'unavailable', mode: 'manual', reason: 'ended' });
  });

  it('a missing input closes capture and stays reported until something replaces it', () => {
    for (const state of [muted, pending, open]) {
      const missing = step(state, { kind: 'missing' });
      expect(missing.mic).toEqual({ kind: 'unavailable', mode: 'manual', reason: 'missing' });
      for (const kind of ['missing', 'mute', 'up', 'hidden', 'undeafen'] as const) {
        expect(step(missing, { kind })).toBe(missing);
      }
      expect(step(missing, { kind: 'granted', mic: state.mic })).toBe(missing);
      expect(step(missing, { kind: 'returned' })).toEqual(muted);
      expect(step(missing, { kind: 'input' })).toEqual(muted);
      expect(step(missing, { kind: 'unmute' }).mic.kind).toBe('requesting');
      expect(step(missing, { kind: 'deafen' }).mic.kind).toBe('deafened');
      const switched = step(missing, { kind: 'mode', mode: 'ptt' });
      expect(switched.mic).toEqual({ kind: 'unavailable', mode: 'ptt', reason: 'missing' });
      expect(step(switched, { kind: 'up' })).toBe(switched);
      expect(step(switched, { kind: 'down' }).mic.kind).toBe('requesting');
    }
    const denied = step(pending, { kind: 'lost', mic: pending.mic, reason: 'denied' });
    expect(step(denied, { kind: 'missing' }).mic).toMatchObject({ reason: 'missing' });
    expect(step(denied, { kind: 'present' })).toBe(denied);
    expect(step(step(muted, { kind: 'missing' }), { kind: 'present' })).toEqual(muted);
  });

  it('a returned device leaves a working microphone alone and a new input closes it', () => {
    for (const state of [muted, pending, open]) {
      expect(step(state, { kind: 'returned' })).toBe(state);
      expect(step(state, { kind: 'present' })).toBe(state);
      expect(step(state, { kind: 'input' })).toEqual(muted);
    }
    const deaf = step(open, { kind: 'deafen' });
    for (const kind of ['missing', 'present', 'returned', 'input'] as const) expect(step(deaf, { kind })).toBe(deaf);
  });

  it('deafen blocks all capture and undeafen never reopens the mic', () => {
    const deaf = step(open, { kind: 'deafen' });
    expect(step(deaf, { kind: 'unmute' })).toBe(deaf);
    const switched = step(deaf, { kind: 'mode', mode: 'ptt' });
    expect(step(switched, { kind: 'down' })).toBe(switched);
    expect(step(switched, { kind: 'undeafen' })).toEqual(ptt);
    expect(step(open, { kind: 'undeafen' })).toBe(open);
  });
});
