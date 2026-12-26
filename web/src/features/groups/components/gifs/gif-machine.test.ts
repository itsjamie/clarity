import { gifTransition, resting, WAITS_MS, wantOf, type Circumstances, type GifEvent, type GifState, type Source } from './gif-machine';

const now: Circumstances = { want: 'motion', pass: 'p', stands: 'gif', saving: false };
const calm: Circumstances = { ...now, want: 'picture', stands: 'still' };
const nothing = { want: 'nothing' } as const;
const picture = { want: 'picture' } as const;
const changed = { kind: 'changed' } as const;
const step = (state: GifState, event: GifEvent, more: Partial<Circumstances> = {}, base = now) => gifTransition(state, event, { ...base, ...more });
const source = (state: GifState): Source => {
  if (!('source' in state)) throw new Error(state.kind);
  return state.source;
};
const loaded = (state: GifState): GifEvent => ({ kind: 'loaded', source: source(state) });
const failed = (state: GifState): GifEvent => ({ kind: 'failed', source: source(state) });

const arriving = step(resting, changed);
const moving = step(arriving, loaded(arriving));
const standing = step(moving, changed, picture);
const loading = step(standing, changed);
const broken = step(arriving, failed(arriving));

it('moves only on screen, in the window in front, and while nobody stopped it', () => {
  expect(wantOf({ sight: 'seen', front: true, plays: true })).toBe('motion');
  expect(wantOf({ sight: 'near', front: true, plays: true })).toBe('picture');
  expect(wantOf({ sight: 'seen', front: false, plays: true })).toBe('picture');
  expect(wantOf({ sight: 'seen', front: true, plays: false })).toBe('picture');
  expect(wantOf({ sight: 'far', front: true, plays: true })).toBe('nothing');
});

describe('a GIF that plays by itself', () => {
  it('loads close to the screen and moves once it is seen', () => {
    expect(step(resting, changed, nothing)).toBe(resting);
    const early = step(resting, changed, picture);
    expect(early).toEqual({ kind: 'loading', source: { of: 'gif', pass: 'p' } });
    expect(step(early, changed)).toBe(early);
    expect(step(early, loaded(early))).toEqual(moving);
    // It was here before anybody saw it.
    expect(step(early, loaded(early), picture)).toEqual(standing);
  });

  it('shows what there is of it from the start when someone waits for it', () => {
    expect(arriving).toEqual({ kind: 'arriving', source: { of: 'gif', pass: 'p' } });
    expect(step(arriving, changed)).toBe(arriving);
    expect(moving).toEqual({ ...arriving, kind: 'moving' });
    // Stopped or out of sight before it was here, it still gets its picture.
    const stopped = step(arriving, changed, picture);
    expect(stopped).toEqual({ ...arriving, kind: 'loading' });
    expect(step(stopped, loaded(arriving), picture)).toEqual(standing);
  });

  it('stands without an image, and keeps its drawing until it can go on', () => {
    expect(standing).toEqual({ ...moving, kind: 'standing' });
    expect(step(standing, changed, picture)).toBe(standing);
    expect(loading).toEqual({ ...moving, kind: 'loading' });
    expect(step(loading, loaded(loading))).toEqual(moving);
  });

  it('keeps nothing far from the screen', () => {
    for (const state of [loading, arriving, moving, standing]) expect(step(state, changed, nothing)).toEqual({ kind: 'resting', pass: 'p' });
    // One that failed begins anew when it is close again.
    expect(step(broken, changed, nothing)).toBe(resting);
  });
});

describe('a GIF that waits for a press', () => {
  const still = step(resting, changed, {}, calm);

  it('shows the small picture and loads the GIF only to play it', () => {
    expect(still).toEqual({ kind: 'loading', source: { of: 'still', pass: 'p' } });
    const shown = step(still, loaded(still), {}, calm);
    expect(shown).toEqual({ ...still, kind: 'standing' });
    expect(step(shown, changed, { want: 'motion' }, calm)).toEqual(loading);
    // Someone is faster than the small picture.
    expect(step(still, changed, { want: 'motion' }, calm)).toEqual(arriving);
  });

  it('takes the first picture of the GIF when the server has no small one, unless the browser saves data', () => {
    expect(step(still, failed(still), {}, calm)).toEqual(loading);
    const bare = step(still, failed(still), { saving: true }, calm);
    expect(bare).toEqual({ ...still, kind: 'standing' });
    expect(step(bare, changed, { want: 'motion', saving: true }, calm)).toEqual(loading);
  });
});

describe('a GIF that does not load', () => {
  it('says so until someone tries again', () => {
    expect(broken).toEqual({ kind: 'failed', pass: 'p', asked: 0 });
    expect(step(broken, changed)).toBe(broken);
    expect(step(broken, changed, picture)).toBe(broken);
    expect(step(broken, { kind: 'again' })).toEqual(arriving);
    expect(step(broken, { kind: 'again' }, {}, calm)).toEqual(loading);
    expect(step(moving, { kind: 'again' })).toBe(moving);
  });

  it('asks by itself whether it is there now, and stops when that is no use', () => {
    const says = (state: GifState, answer: 'here' | 'gone' | 'refused' | 'away') => step(state, { kind: 'answered', to: state, answer });
    expect(says(broken, 'here')).toEqual(arriving);
    const once = says(broken, 'refused');
    expect(once).toEqual({ ...broken, asked: 1 });
    const over = { ...broken, asked: WAITS_MS.length };
    expect(says(says(once, 'refused'), 'refused')).toEqual(over);
    expect(says(broken, 'gone')).toEqual(over);
    // Nobody answered. It waits anew, and does not count that.
    expect(says(broken, 'away')).toEqual(broken);
    expect(says(broken, 'away')).not.toBe(broken);
    const late = { kind: 'answered', to: broken, answer: 'here' } as const;
    for (const state of [once, arriving, moving, resting]) expect(step(state, late)).toBe(state);
  });

  it('goes on by itself with the pass of a server that started again', () => {
    expect(step(broken, changed, { pass: 'q' })).toEqual({ kind: 'arriving', source: { of: 'gif', pass: 'q' } });
    // The new pass was here first.
    for (const state of [loading, arriving]) expect(step(state, failed(state), { pass: 'q' })).toEqual({ ...state, source: { of: 'gif', pass: 'q' } });
    const still = step(resting, changed, {}, calm);
    expect(step(still, failed(still), { pass: 'q' }, calm)).toEqual({ kind: 'loading', source: { of: 'still', pass: 'q' } });
  });
});

it('keeps the address of what has loaded when the pass changes', () => {
  for (const state of [loading, arriving, moving]) expect(step(state, changed, { pass: 'q' })).toBe(state);
  expect(step(standing, changed, { pass: 'q', want: 'picture' })).toBe(standing);
  expect(step(standing, changed, { pass: 'q' })).toEqual(loading);
  const away = step(moving, changed, nothing);
  expect(step(away, changed, { pass: 'q' })).toEqual(arriving);
});

it('ignores an image that it no longer waits for', () => {
  const next = step(broken, changed, { pass: 'q' });
  for (const event of [loaded(arriving), failed(arriving)]) {
    expect(step(next, event, { pass: 'q' })).toBe(next);
    expect(step(resting, event)).toBe(resting);
    expect(step(standing, event)).toBe(standing);
    expect(step(broken, event)).toBe(broken);
  }
});
