import { categories } from '@/generated/emoji';

const count = (list: typeof categories) => list.flatMap(({ emoji }) => emoji).length;
const from = (version: number) => categories.flatMap(({ emoji }) => emoji).filter(({ since }) => since === version);

/** A canvas where these emoji have a color and everything else is black. */
function draws(color: (text: string) => readonly number[]) {
  let pixel: readonly number[] = [];
  const getContext = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    clearRect: () => { pixel = [0, 0, 0, 0]; }, fillText: (text: string) => { pixel = color(text); },
    getImageData: () => ({ data: Uint8ClampedArray.from([...pixel, ...pixel]) }),
  } as never);
  return getContext;
}
/** What it finds out stays for the life of the page. */
const fresh = async () => {
  vi.resetModules();
  return import('./offered-emoji');
};
const yellow = [250, 200, 40, 255], black = [0, 0, 0, 255], noise = [3, 0, 2, 255];

afterEach(() => vi.restoreAllMocks());

it('leaves out what an older system cannot draw, and tries only once', async () => {
  const fifteen = new Set(from(15).map(({ text }) => text));
  const canvas = draws(text => fifteen.has(text) ? noise : yellow);
  const { canDraw, offeredEmoji } = await fresh();
  const offered = offeredEmoji();
  expect(count(categories) - count(offered)).toBe(fifteen.size);
  expect(offered.map(({ name }) => name)).toEqual(categories.map(({ name }) => name));
  expect(from(15).some(canDraw)).toBe(false);
  expect(from(14).every(canDraw)).toBe(true);
  expect(canvas).toHaveBeenCalledTimes(2);
});

it('offers in a search what a second colon would put in, then the rest, and nothing that this device cannot draw', async () => {
  draws(() => black);
  const all = await fresh();
  const first = (typed: string, { searchOffered } = all) => searchOffered(typed)[0]?.text;
  // All four are the keyword of one that comes earlier in the list.
  expect(['eyes', 'heart', 'star', 'joy'].map(typed => first(typed))).toEqual(['👀', '❤️', '⭐', '😂']);
  expect(all.searchOffered('red_he')).toEqual(all.searchOffered('red he'));
  expect(new Set(all.searchOffered('heart')).size).toBe(all.searchOffered('heart').length);
  expect(all.searchOffered(' ')).toEqual([]);

  expect(first('jellyfish')).toBe('🪼');
  draws(text => text === '😀' || !from(15).some(emoji => emoji.text === text) ? yellow : noise);
  expect(first('jellyfish', await fresh())).toBeUndefined();
});

it('leaves out nothing when the browser cannot tell', async () => {
  draws(() => black);
  expect((await fresh()).offeredEmoji()).toEqual(categories);
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  expect((await fresh()).offeredEmoji()).toEqual(categories);
});
