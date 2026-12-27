import { describe, expect, it } from 'vitest';
import { heard, resting, transition, voiceGrant, type Mic, type VoiceEvent, type VoiceState } from './voice-machine';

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
const replacing = step(open, { kind: 'input' });
const deafened = step(open, { kind: 'deafen' });
const reconnected = step(joining, { kind: 'connected', session, initial: { kind: 'reconnected', mode: 'manual' } });
const testing = (state: VoiceState) => step(state, { kind: 'test' });

describe('voice session', () => {
  it('chooses one control socket and gives peer signaling precedence over screen control', () => {
    expect(voiceGrant({ peerTicket: 'a', screenTicket: 'b' })).toEqual({ kind: 'peers', ticket: 'a' });
    expect(voiceGrant({ peerTicket: 'a' })).toEqual({ kind: 'peers', ticket: 'a' });
    expect(voiceGrant({ screenTicket: 'b' })).toEqual({ kind: 'screens', ticket: 'b' });
    expect(voiceGrant({})).toEqual({ kind: 'legacy' });
  });

  it('hiding retires pending grants and PTT without interrupting an established manual call', () => {
    for (const state of [pending, held, talking, step(talking, { kind: 'input' })]) {
      const hidden = step(state, { kind: 'hidden' });
      expect(hidden.mic).toEqual({ kind: 'muted', mode: state.mic.mode });
      expect(step(hidden, { kind: 'granted', mic: state.mic })).toBe(hidden);
    }
    for (const state of [muted, ptt, open, replacing, reconnected, deafened, testing(open)]) {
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
    expect(step(muted, { kind: 'mute' })).toBe(muted);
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
    expect(step(retry, { kind: 'lost', mic: held.mic, reason: 'blocked' })).toBe(retry);
    expect(step(retry, { kind: 'lost', mic: retry.mic, reason: 'blocked' }).mic)
      .toEqual({ kind: 'unavailable', mode: 'ptt', reason: 'blocked' });
    expect(step(open, { kind: 'lost', mic: open.mic, reason: 'ended' }).mic)
      .toEqual({ kind: 'unavailable', mode: 'manual', reason: 'ended' });
  });

  it('a missing input closes capture and stays reported until something replaces it', () => {
    for (const state of [muted, pending, open, replacing, reconnected]) {
      const missing = step(state, { kind: 'missing' });
      expect(missing.mic).toEqual({ kind: 'unavailable', mode: 'manual', reason: 'missing' });
      for (const kind of ['missing', 'up', 'hidden', 'undeafen', 'processing', 'tested'] as const) {
        expect(step(missing, { kind })).toBe(missing);
      }
      expect(step(missing, { kind: 'granted', mic: state.mic })).toBe(missing);
      expect(step(missing, { kind: 'mute' })).toEqual(muted);
      expect(step(missing, { kind: 'returned' })).toEqual(muted);
      expect(step(missing, { kind: 'input' })).toEqual(muted);
      expect(step(missing, { kind: 'unmute' }).mic.kind).toBe('requesting');
      expect(step(missing, { kind: 'deafen' }).mic.kind).toBe('deafened');
      const switched = step(missing, { kind: 'mode', mode: 'ptt' });
      expect(switched.mic).toEqual({ kind: 'unavailable', mode: 'ptt', reason: 'missing' });
      expect(step(switched, { kind: 'up' })).toBe(switched);
      expect(step(switched, { kind: 'down' }).mic.kind).toBe('requesting');
    }
    const failed = step(pending, { kind: 'lost', mic: pending.mic, reason: 'failed' });
    expect(step(failed, { kind: 'missing' }).mic).toMatchObject({ reason: 'missing' });
    expect(step(failed, { kind: 'present' })).toBe(failed);
    expect(step(step(muted, { kind: 'missing' }), { kind: 'present' })).toEqual(muted);
  });

  it('a returned device leaves a working microphone alone', () => {
    for (const state of [muted, pending, open, replacing, reconnected]) {
      expect(step(state, { kind: 'returned' })).toBe(state);
      expect(step(state, { kind: 'present' })).toBe(state);
    }
    for (const kind of ['missing', 'present', 'returned', 'input', 'processing'] as const) {
      expect(step(deafened, { kind })).toBe(deafened);
    }
  });

  it.each(['input', 'processing'] as const)('a new %s keeps an open microphone open and a muted one muted', kind => {
    for (const state of [muted, ptt, reconnected]) expect(step(state, { kind })).toBe(state);
    for (const state of [open, talking]) {
      const next = step(state, { kind });
      expect(next.mic).toEqual({ kind: 'replacing', mode: state.mic.mode });
      expect(heard(next.mic)).toBe(true);
      expect(step(next, { kind: 'granted', mic: state.mic })).toBe(next);
      expect(step(next, { kind: 'granted', mic: next.mic })).toEqual(state);
      const again = step(next, { kind });
      expect(again.mic).toEqual(next.mic);
      expect(step(again, { kind: 'granted', mic: next.mic })).toBe(again);
    }
    const asked = step(pending, { kind });
    expect(asked.mic).toEqual(pending.mic);
    expect(step(asked, { kind: 'granted', mic: pending.mic })).toBe(asked);
  });

  it('a microphone that is being replaced can still be closed, and closes when the new one fails', () => {
    expect(step(replacing, { kind: 'mute' })).toEqual(muted);
    expect(step(replacing, { kind: 'deafen' }).mic.kind).toBe('deafened');
    expect(step(replacing, { kind: 'mode', mode: 'ptt' })).toEqual(ptt);
    expect(step(replacing, { kind: 'unmute' })).toBe(replacing);
    expect(step(step(talking, { kind: 'input' }), { kind: 'up' })).toEqual(ptt);
    expect(step(replacing, { kind: 'lost', mic: open.mic, reason: 'ended' })).toBe(replacing);
    expect(step(replacing, { kind: 'lost', mic: replacing.mic, reason: 'failed' }).mic)
      .toEqual({ kind: 'unavailable', mode: 'manual', reason: 'failed' });
  });

  it('deafen blocks all capture and undeafen never reopens the mic', () => {
    const deaf = step(open, { kind: 'deafen' });
    expect(step(deaf, { kind: 'unmute' })).toBe(deaf);
    const switched = step(deaf, { kind: 'mode', mode: 'ptt' });
    expect(step(switched, { kind: 'down' })).toBe(switched);
    expect(step(switched, { kind: 'undeafen' })).toEqual(ptt);
    expect(step(open, { kind: 'undeafen' })).toBe(open);
  });

  it('tells after a lost connection that the open microphone is closed, until its owner decides', () => {
    expect(heard(reconnected.mic)).toBe(false);
    expect(step(reconnected, { kind: 'down' })).toBe(reconnected);
    expect(step(reconnected, { kind: 'mute' })).toEqual(muted);
    expect(step(reconnected, { kind: 'unmute' })).toEqual(pending);
    expect(step(reconnected, { kind: 'deafen' })).toEqual(deafened);
    expect(step(reconnected, { kind: 'mode', mode: 'ptt' })).toEqual(ptt);
  });

  it('remembers only for the notice that the microphone was open, never to open it again', () => {
    for (const state of [open, replacing, reconnected, testing(open)]) {
      expect(resting(state.mic)).toEqual({ kind: 'reconnected', mode: 'manual' });
    }
    for (const state of [muted, pending, step(open, { kind: 'missing' }), testing(muted)]) {
      expect(resting(state.mic)).toEqual({ kind: 'muted', mode: 'manual' });
    }
    for (const state of [ptt, held, talking]) expect(resting(state.mic)).toEqual({ kind: 'muted', mode: 'ptt' });
    for (const state of [deafened, testing(deafened)]) expect(resting(state.mic)).toEqual({ kind: 'deafened', mode: 'manual' });
  });

  it('a test closes the microphone for the call and puts back what it found', () => {
    const missing = step(muted, { kind: 'missing' });
    const cases: [typeof muted, Mic][] = [
      [muted, muted.mic], [reconnected, muted.mic], [missing, muted.mic], [pending, muted.mic],
      [open, replacing.mic], [replacing, replacing.mic], [deafened, deafened.mic],
      [ptt, ptt.mic], [held, ptt.mic], [talking, ptt.mic],
    ];
    for (const [before, after] of cases) {
      const test = testing(before);
      expect(test.mic.kind).toBe('testing');
      expect(heard(test.mic)).toBe(false);
      expect(step(test, { kind: 'granted', mic: before.mic })).toBe(test);
      expect(step(test, { kind: 'tested' }).mic).toEqual(after);
      expect(step(before, { kind: 'tested' })).toBe(before);
    }
  });

  it('during a test keys, unmute and device news change nothing', () => {
    for (const test of [testing(open), testing(ptt)]) {
      for (const kind of ['test', 'unmute', 'down', 'up', 'input', 'processing', 'missing', 'present', 'returned'] as const) {
        expect(step(test, { kind })).toBe(test);
      }
    }
  });

  it('mute, deafen and another mode during a test decide what comes back', () => {
    const after = (state: typeof muted, ...kinds: VoiceEvent['kind'][]) =>
      kinds.reduce((current, kind) => step(current, { kind } as VoiceEvent), testing(state)).mic;
    expect(after(open, 'mute', 'tested')).toEqual(muted.mic);
    expect(after(open, 'deafen', 'tested')).toEqual(deafened.mic);
    expect(after(deafened, 'undeafen', 'tested')).toEqual(muted.mic);
    expect(testing(muted)).toEqual(step(testing(muted), { kind: 'undeafen' }));
    expect(after(deafened, 'mute', 'tested')).toEqual(deafened.mic);
    const switched = step(testing(open), { kind: 'mode', mode: 'ptt' });
    expect(step(switched, { kind: 'tested' })).toEqual(ptt);
    const deaf = step(testing(deafened), { kind: 'mode', mode: 'ptt' });
    expect(step(deaf, { kind: 'tested' }).mic).toEqual({ kind: 'deafened', mode: 'ptt' });
  });
});
