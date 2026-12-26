import type { Gif, GifPage } from '@/generated/protocol';
import { gifSearchTransition, popular, searchWords, type GifSearchState, type GifSearchEvent } from './gif-search-machine';

const gif = (name: string): Gif => ({ name, title: name, width: 200, height: 100, still: true });
const page = (names: string, next?: number): GifPage => ({ gifs: names.split(' ').filter(Boolean).map(gif), next });
const names = ({ gifs }: GifSearchState) => gifs.map(({ name }) => name).join(' ');

/** Follows events. An answer goes to the state that it finds. */
function after(state: GifSearchState, ...events: (GifSearchEvent | GifPage | 'busy' | 'failed')[]) {
  return events.reduce<GifSearchState>((state, event) =>
    gifSearchTransition(state, typeof event === 'object' && 'kind' in event ? event : { kind: 'answered', to: state, answer: event }), state);
}
const typed = (words: string) => ({ kind: 'typed', words }) as const;
const [search, more, again] = (['search', 'more', 'again'] as const).map(kind => ({ kind })) as [GifSearchEvent, GifSearchEvent, GifSearchEvent];

it('starts with what is popular', () => {
  expect(popular).toMatchObject({ kind: 'loading', words: '', page: 1 });
  expect(after(popular, page('a b', 2))).toMatchObject({ kind: 'more', words: '', gifs: [gif('a'), gif('b')], page: 2 });
});

it('takes the GIFs for other words away at the first key, and searches once nobody types', () => {
  const found = after(popular, page('a b', 2));
  const typing = after(found, typed('c'));
  expect(typing).toEqual({ kind: 'typing', words: 'c', gifs: [] });
  expect(after(typing, typed('cat'), search)).toMatchObject({ kind: 'loading', words: 'cat', gifs: [], page: 1 });
  // A space at the end is no other search.
  expect(after(found, typed(''))).toBe(found);
  expect(after(typing, typed('c'))).toBe(typing);
  // The timer of before finds nothing to do.
  expect(after(found, search)).toBe(found);
});

it('drops the answer to an older search, whatever it is', () => {
  const cat = after(popular, typed('cat'), search);
  const dog = after(cat, typed('dog'), search);
  for (const answer of [page('cat'), 'failed', 'busy'] as const) {
    const late = { kind: 'answered', to: cat, answer } as const;
    expect(gifSearchTransition(dog, late)).toBe(dog);
    expect(after(cat, typed('ca'), late)).toMatchObject({ kind: 'typing', words: 'ca', gifs: [] });
  }
  // Back at the same words it is another search all the same.
  const back = after(dog, typed('cat'), search);
  expect(gifSearchTransition(back, { kind: 'answered', to: cat, answer: page('old') })).toBe(back);
  expect(names(after(dog, page('dog')))).toBe('dog');
});

it('goes on page after page, each one once, until there are no more', () => {
  const first = after(popular, page('a b', 2));
  const second = after(first, more);
  expect(second).toMatchObject({ kind: 'loading', page: 2 });
  // Scrolling on asks again and again.
  expect(after(second, more)).toBe(second);
  const third = after(second, page('b c', 3));
  expect(third).toMatchObject({ kind: 'more', page: 3 });
  expect(names(third)).toBe('a b c');
  const end = after(third, more, page('d'));
  expect(end).toMatchObject({ kind: 'end' });
  expect(names(end)).toBe('a b c d');
  expect(after(end, more)).toBe(end);
});

it('keeps what is there when a page does not come, and tries that page again', () => {
  for (const trouble of ['busy', 'failed'] as const) {
    const state = after(popular, page('a b', 2), more, trouble);
    expect(state).toMatchObject({ kind: trouble, page: 2 });
    expect(names(state)).toBe('a b');
    expect(after(state, more)).toBe(state);
    expect(names(after(state, again, page('c')))).toBe('a b c');
    expect(after(popular, trouble, again)).toMatchObject({ kind: 'loading', page: 1 });
  }
  const found = after(popular, page('a'));
  expect(after(found, again)).toBe(found);
});

it('stays refused until there is a page', () => {
  const refused = after(popular, page('a b', 2), more, 'busy');
  const still = after(refused, 'busy');
  expect(still).toEqual(refused);
  // It is another try, so the answer to the one before is too late.
  expect(gifSearchTransition(still, { kind: 'answered', to: refused, answer: page('old') })).toBe(still);
  expect(names(after(still, page('c')))).toBe('a b c');
  expect(after(still, 'failed')).toMatchObject({ kind: 'failed', page: 2 });
});

it('knows when there is nothing', () => {
  expect(after(popular, typed('xyz'), search, page(''))).toEqual({ kind: 'end', words: 'xyz', gifs: [] });
  // The server leaves out what it cannot use, which can be a whole page.
  expect(after(popular, page('', 2), more, page('a'))).toMatchObject({ kind: 'end', gifs: [gif('a')] });
});

it('ends after three pages in a row that brought nothing new', () => {
  const two = [page('a', 2), more, page('', 3), more, page('a', 4)];
  expect(after(popular, ...two)).toMatchObject({ kind: 'more', page: 4 });
  expect(after(popular, ...two, more, page('', 5))).toMatchObject({ kind: 'end', gifs: [gif('a')] });
  expect(after(popular, ...two, more, page('b', 5), more, page('', 6), more, page('', 7))).toMatchObject({ kind: 'more', page: 7 });
  // Other words begin anew.
  expect(after(popular, ...two, typed('cat'), search, page('', 2), more, page('', 3))).toMatchObject({ kind: 'more', page: 3 });
});

it('searches for one line that is not too long', () => {
  expect(searchWords('  happy \t cat\u0007 ')).toBe('happy cat');
  expect(searchWords(' ')).toBe('');
  expect(Array.from(searchWords('👋'.repeat(100)))).toHaveLength(80);
  expect(searchWords('a'.repeat(79) + ' cat')).toBe('a'.repeat(79));
});
