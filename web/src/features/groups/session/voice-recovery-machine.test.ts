import { expect, it } from 'vitest';
import { recover, remaining, type VoiceRecovery } from './voice-recovery-machine';

const now = { wall: 10, monotonic: 20 };
const lost = { kind: 'interrupted', target: { groupId: 'g', channelId: 'a' }, now } as const;
const idle: VoiceRecovery = { kind: 'inactive' };
const wait = recover(idle, lost);
const attempt = recover(wait, { kind: 'retry', now });

it('gives only the first interruption ownership and cancels waiting and active attempts', () => {
  expect(wait).toMatchObject({ kind: 'waiting', delay: 1500 });
  expect(attempt).toMatchObject({ kind: 'attempting', attempt: 1 });
  for (const s of [wait, attempt]) {
    expect(recover(s, { ...lost, target: { groupId: 'g', channelId: 'b' } })).toBe(s);
    const stopped = recover(s, { kind: 'stop' });
    expect(stopped).toEqual(idle);
    expect(recover(stopped, { kind: 'retry', now })).toBe(stopped);
    expect(recover(stopped, { kind: 'transient', now })).toBe(stopped);
  }
  expect(recover(wait, { kind: 'transient', now })).toBe(wait);
  expect(recover(attempt, { kind: 'retry', now })).toBe(attempt);
});

it('backs off within one fixed deadline even if a clock stops or goes backwards', () => {
  let state = attempt;
  for (const delay of [3000, 6000, 10000, 10000]) {
    state = recover(state, { kind: 'transient', now });
    expect(state).toMatchObject({ kind: 'waiting', delay, start: now });
    state = recover(state, { kind: 'retry', now });
  }
  if (state.kind !== 'attempting') throw new Error('missing attempt');
  const last = { wall: 60_009, monotonic: 5 };
  expect(remaining(state, last)).toBe(1);
  expect(recover(state, { kind: 'transient', now: last })).toMatchObject({ delay: 1 });
  expect(recover(wait, { kind: 'retry', now: { wall: 60_010, monotonic: 20 } })).toEqual(idle);
  expect(recover(state, { kind: 'transient', now: { wall: 0, monotonic: 60_020 } })).toEqual(idle);
});
