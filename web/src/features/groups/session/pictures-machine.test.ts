import { galleryTransition, nextPicture, noPictures, type Gallery, type GalleryEvent } from './pictures-machine';

const at = { groupId: 'g', channelId: 't' };
const image = {} as ImageBitmap;
const after = (...events: GalleryEvent[]) => events.reduce(galleryTransition, noPictures);
const near = (id: string): GalleryEvent => ({ kind: 'near', id, at });
const ask = (id: string): GalleryEvent => ({ kind: 'ask', id, at });
const start = (id: string, now = 0): GalleryEvent => ({ kind: 'start', id, now });
const loaded = (id: string): GalleryEvent => ({ kind: 'loaded', id, image });
const failed = (id: string, error: 'unavailable' | 'rateLimited' | 'limitReached' | 'notFound', now = 0): GalleryEvent => ({ kind: 'failed', id, error, now });
const far = (id: string): GalleryEvent => ({ kind: 'far', id });
const kinds = ({ pictures }: Gallery) => Object.fromEntries([...pictures].map(([id, { kind }]) => [id, kind]));

it('loads what is near the screen one after the other', () => {
  const both = after(near('a'), near('b'));
  expect(nextPicture(both, 0)).toEqual({ kind: 'start', id: 'a', at, asked: false });
  const loading = galleryTransition(both, start('a'));
  expect(kinds(loading)).toEqual({ a: 'loading', b: 'waiting' });
  expect(nextPicture(loading, 0)).toBeUndefined();
  const shown = galleryTransition(loading, loaded('a'));
  expect(shown.pictures.get('a')).toEqual({ kind: 'shown', image });
  expect(nextPicture(shown, 0)).toMatchObject({ id: 'b' });
});

it('gives up a place in the line when the message scrolls away, but not a transfer that began', () => {
  expect(kinds(after(near('a'), near('b'), start('a'), far('a'), far('b')))).toEqual({ a: 'loading' });
  // Someone asked for this one.
  expect(kinds(after(near('a'), ask('a'), far('a')))).toEqual({ a: 'waiting' });
});

it('loads what someone asks for before anything else, and says at once why it failed', () => {
  const asked = after(near('a'), near('b'), ask('b'));
  expect(nextPicture(asked, 0)).toMatchObject({ kind: 'start', id: 'b', asked: true });
  const state = [start('b'), failed('b', 'limitReached')].reduce(galleryTransition, asked);
  expect(state.pictures.get('b')).toEqual({ kind: 'failed', asked: true, error: 'limitReached' });
  // It took no time from the others, and it is another try to ask again.
  expect(state).toMatchObject({ rest: 0, starts: [] });
  expect(nextPicture(galleryTransition(state, ask('b')), 0)).toMatchObject({ id: 'b' });
});

it('starts twelve in a minute by itself, so that people can still move files', () => {
  const many = Array.from({ length: 12 }, (_, index) => 'm' + index);
  const busy = after(...many.flatMap((id, index) => [near(id), start(id, index * 100), loaded(id)]), near('next'));
  expect(nextPicture(busy, 2_000)).toEqual({ kind: 'wait', wait: 58_000 });
  expect(nextPicture(busy, 60_000)).toMatchObject({ kind: 'start', id: 'next' });
  // Nobody who asks has to wait for that.
  expect(nextPicture(galleryTransition(busy, ask('next')), 2_000)).toMatchObject({ kind: 'start', id: 'next' });
  // What is over does not add up.
  expect(galleryTransition(busy, start('next', 60_050)).starts).toHaveLength(12);
});

it('rests after an error that passes and stops after three tries', () => {
  const once = after(near('a'), start('a'), failed('a', 'limitReached', 1_000));
  expect(kinds(once)).toEqual({ a: 'waiting' });
  expect(nextPicture(once, 1_000)).toEqual({ kind: 'wait', wait: 5_000 });
  expect(nextPicture(once, 6_000)).toMatchObject({ kind: 'start', id: 'a' });
  const thrice = [start('a'), failed('a', 'unavailable'), start('a'), failed('a', 'rateLimited')].reduce(galleryTransition, once);
  expect(thrice.pictures.get('a')).toEqual({ kind: 'failed', asked: false, error: 'rateLimited' });
  expect(nextPicture(thrice, 0)).toBeUndefined();
  // It gets another chance when it comes back on screen.
  expect(kinds([far('a'), near('a')].reduce(galleryTransition, thrice))).toEqual({ a: 'waiting' });
});

it('leaves a file alone that is gone, also when it comes back on screen', () => {
  const gone = after(near('a'), start('a'), failed('a', 'notFound'));
  expect(gone).toMatchObject({ rest: 0 });
  expect(kinds([far('a'), near('a')].reduce(galleryTransition, gone))).toEqual({ a: 'failed' });
});

it('keeps forty decoded and lets go of the ones that left the screen first', () => {
  const many = Array.from({ length: 40 }, (_, index) => 'm' + index);
  const full = after(...many.flatMap(id => [near(id), start(id), loaded(id)]), far('m0'), far('m1'), far('m2'),
    // Someone went back to this one for a moment.
    near('m0'), far('m0'), near('next'), start('next'));
  const next = galleryTransition(full, loaded('next'));
  expect(next.pictures.size).toBe(40);
  expect(next.pictures.has('m1')).toBe(false);
  // Nothing on screen goes, however many there are.
  const all = after(...[...many, 'one more'].flatMap(id => [near(id), start(id), loaded(id)]));
  expect(all.pictures.size).toBe(41);
});

it('ignores what ends after its message is gone, or did not begin', () => {
  const gone = after(near('a'), start('a'), { kind: 'keep', ids: new Set() });
  expect(gone.pictures.size).toBe(0);
  expect(gone.near.size).toBe(0);
  for (const event of [start('a'), loaded('a'), failed('a', 'unavailable')]) expect(galleryTransition(gone, event)).toBe(gone);
  const waiting = after(near('a'));
  expect(galleryTransition(waiting, loaded('a'))).toBe(waiting);
  const shown = after(near('a'), start('a'), loaded('a'));
  expect(galleryTransition(shown, ask('a'))).toBe(shown);
  expect(galleryTransition(shown, { kind: 'keep', ids: new Set(['a', 'b']) })).toBe(shown);
});
