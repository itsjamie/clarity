import { idle, playerTransition as step, type Clip, type Player } from './player-machine';

const media = { type: 'available', kind: 'voice', name: 'Voice message.webm', size: 5, milliseconds: 12_000, poster: false, expiresAt: 0 } as const;
const clip = (id: string, from: Clip['from'] = { at: { groupId: 'g', channelId: 't' }, media }): Clip => ({ id, milliseconds: 12_000, from });
const file = new Blob(['sound']);
const ticket = Symbol('first');
const a = clip('a');
const loading = step(idle, { kind: 'press', clip: a, ticket });
const playing = step(loading, { kind: 'loaded', ticket, file });
const paused = step(playing, { kind: 'press', clip: a, ticket });

describe('a player of voice messages', () => {
  it('fetches the file at the first press, and only then', () => {
    expect(loading).toEqual({ kind: 'loading', clip: a, at: 0, ticket });
    expect(playing).toEqual({ kind: 'playing', clip: a, at: 0, file });
    expect(paused).toEqual({ kind: 'paused', clip: a, at: 0, file });
    expect(step(paused, { kind: 'press', clip: a, ticket })).toEqual(playing);
    // Before it is sent, the file is here.
    const own = clip('own', file);
    expect(step(idle, { kind: 'press', clip: own, ticket })).toEqual({ kind: 'playing', clip: own, at: 0, file });
  });

  it('gives up loading at a second press, and what still comes changes nothing', () => {
    expect(step(loading, { kind: 'press', clip: a, ticket })).toBe(idle);
    const again = step(idle, { kind: 'press', clip: a, ticket: Symbol('second') });
    expect(step(again, { kind: 'loaded', ticket, file })).toBe(again);
    expect(step(again, { kind: 'failed', ticket, error: 'late' })).toBe(again);
    expect(step(idle, { kind: 'loaded', ticket, file })).toBe(idle);
  });

  it('plays one at a time', () => {
    const b = clip('b');
    for (const state of [loading, playing, paused]) expect(step(state, { kind: 'press', clip: b, ticket })).toEqual({ kind: 'loading', clip: b, at: 0, ticket });
  });

  it('goes to a place in the message, also before it was heard', () => {
    expect(step(idle, { kind: 'seek', clip: a, at: 3_000, ticket })).toEqual({ kind: 'loading', clip: a, at: 3_000, ticket });
    const later = step(loading, { kind: 'seek', clip: a, at: 4_000, ticket: Symbol('other') });
    expect(step(later, { kind: 'loaded', ticket, file })).toEqual({ kind: 'playing', clip: a, at: 4_000, file });
    const halfway = step(step(playing, { kind: 'time', at: 2_000 }), { kind: 'hold' });
    expect(step(halfway, { kind: 'seek', clip: a, at: 5_000, ticket })).toEqual({ kind: 'paused', clip: a, at: 5_000, file });
    expect(step(playing, { kind: 'seek', clip: a, at: 99_000, ticket })).toMatchObject({ kind: 'playing', at: 12_000 });
    expect(step(playing, { kind: 'seek', clip: a, at: -1, ticket })).toMatchObject({ at: 0 });
  });

  it('plays from the chosen place after it was heard to the end, like before it was heard', () => {
    const over = step(step(playing, { kind: 'time', at: 11_990 }), { kind: 'ended' });
    expect(step(over, { kind: 'seek', clip: a, at: 5_000, ticket })).toEqual({ kind: 'playing', clip: a, at: 5_000, file });
  });

  it('follows the sound, never past its end, and waits at the start afterwards', () => {
    const near = step(playing, { kind: 'time', at: 11_990 });
    expect(near).toMatchObject({ kind: 'playing', at: 11_990 });
    expect(step(near, { kind: 'time', at: 12_040 })).toMatchObject({ at: 12_000 });
    expect(step(near, { kind: 'ended' })).toEqual(paused);
    // Some browsers say that it paused before they say that it ended.
    expect(step(step(near, { kind: 'hold' }), { kind: 'ended' })).toEqual(paused);
    expect(step(paused, { kind: 'time', at: 500 })).toBe(paused);
  });

  it('can be paused and started from outside', () => {
    expect(step(playing, { kind: 'hold' })).toEqual(paused);
    expect(step(paused, { kind: 'hold' })).toBe(paused);
    expect(step(paused, { kind: 'resume' })).toEqual(playing);
    expect(step(playing, { kind: 'resume' })).toBe(playing);
    for (const kind of ['hold', 'resume', 'ended', 'foreign'] as const) expect(step(loading, { kind })).toBe(loading);
  });

  it('makes room for another sound', () => {
    expect(step(playing, { kind: 'yield' })).toEqual(paused);
    expect(step(loading, { kind: 'yield' })).toBe(idle);
    for (const state of [idle, paused] satisfies Player[]) expect(step(state, { kind: 'yield' })).toBe(state);
  });

  it('says why nothing is heard, and tries again at a press', () => {
    const failed = step(loading, { kind: 'failed', ticket, error: 'offline' });
    expect(failed).toEqual({ kind: 'failed', clip: a, error: 'offline' });
    expect(step(failed, { kind: 'press', clip: a, ticket })).toEqual(loading);
    expect(step(playing, { kind: 'silent', error: 'no speakers' })).toEqual({ kind: 'failed', clip: a, error: 'no speakers' });
  });

  it('keeps what this browser cannot play, to save it', () => {
    const foreign = step(playing, { kind: 'foreign' });
    expect(foreign).toEqual({ kind: 'foreign', clip: a, file });
    expect(step(foreign, { kind: 'press', clip: a, ticket })).toBe(foreign);
    expect(step(foreign, { kind: 'seek', clip: a, at: 1, ticket })).toBe(foreign);
  });

  it('forgets everything on stop', () => {
    for (const state of [loading, playing, paused] satisfies Player[]) expect(step(state, { kind: 'stop' })).toBe(idle);
    expect(step(idle, { kind: 'stop' })).toBe(idle);
  });
});
