import { soundTestTransition as step, type SoundTest } from './sound-test-machine';

const idle: SoundTest = { kind: 'idle' };
const ticket = Symbol();
const start = { kind: 'start', ticket, output: 'headset' } as const;
const playing = step(idle, start);

describe('test of the speakers', () => {
  it('plays one sound at a time, until it ended or failed', () => {
    expect(playing).toEqual({ kind: 'playing', ticket, output: 'headset' });
    expect(step(playing, { ...start, ticket: Symbol() })).toBe(playing);
    expect(step(playing, { kind: 'ended', ticket })).toEqual(idle);
    const failed = step(playing, { kind: 'failed', ticket });
    expect(failed).toEqual({ kind: 'failed' });
    expect(step(failed, start)).toEqual(playing);
  });

  it('takes back a failure when other speakers are chosen', () => {
    expect(step({ kind: 'failed' }, { kind: 'change' })).toEqual(idle);
    for (const state of [idle, playing]) expect(step(state, { kind: 'change' })).toBe(state);
  });

  it('ignores the end of an earlier sound', () => {
    const next = step(idle, { ...start, ticket: Symbol() });
    for (const state of [idle, next]) for (const kind of ['ended', 'failed'] as const) expect(step(state, { kind, ticket })).toBe(state);
  });
});
