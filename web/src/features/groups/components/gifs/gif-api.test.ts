import type { Gif } from '@/generated/protocol';
import { askForGif, gifAddress, searchGifs } from './gif-api';

const cat: Gif = { name: 'cat_1.gif', title: 'Cat waves', width: 498, height: 281, still: true };
const search = { pass: 'secret-pass', query: 'my cat', page: 2 };
const fetched = vi.fn<typeof fetch>();
const answer = (body: unknown, status = 200) => fetched.mockResolvedValueOnce(new Response(JSON.stringify(body), { status }));
const find = (signal = new AbortController().signal) => searchGifs(search, signal);

beforeEach(() => vi.stubGlobal('fetch', fetched.mockReset()));
afterEach(() => vi.unstubAllGlobals());

it('keeps the words of a search out of the address', async () => {
  answer({ gifs: [cat], next: 3 });
  await expect(find()).resolves.toEqual({ gifs: [cat], next: 3 });
  const [address, request] = fetched.mock.lastCall!;
  expect(address).toBe('/api/v1/gifs/search');
  expect(request).toMatchObject({ method: 'POST', cache: 'no-store', body: JSON.stringify(search) });
});

it('knows too many searches, and everything else that goes wrong', async () => {
  const refused = { code: 'rate_limited', message: 'Too many GIF requests.' };
  answer(refused, 429);
  await expect(find()).resolves.toBe('busy');
  for (const status of [400, 403, 404, 500, 503]) {
    answer(refused, status);
    await expect(find(), String(status)).resolves.toBe('failed');
  }
  // Someone else answers, such as a proxy with a page of its own.
  fetched.mockResolvedValueOnce(new Response('<html>', { status: 200 }));
  await expect(find()).resolves.toBe('failed');
  answer({ gifs: [{ ...cat, name: 7 }] });
  await expect(find()).resolves.toBe('failed');
  fetched.mockRejectedValueOnce(new TypeError('Failed to fetch'));
  await expect(find()).resolves.toBe('failed');
});

it('asks for a GIF without loading it, and tells one that is gone from trouble that passes', async () => {
  const ask = () => askForGif('cat_1.gif', 'a b', new AbortController().signal);
  for (const [status, said] of [[200, 'here'], [404, 'gone'], [403, 'refused'], [429, 'refused'], [503, 'refused']] as const) {
    fetched.mockResolvedValueOnce(new Response(null, { status }));
    await expect(ask(), String(status)).resolves.toBe(said);
  }
  expect(fetched.mock.lastCall).toMatchObject(['/api/v1/gifs/file/cat_1.gif?pass=a%20b', { method: 'HEAD', cache: 'no-store' }]);
  fetched.mockRejectedValueOnce(new TypeError('Failed to fetch'));
  await expect(ask()).resolves.toBe('away');
});

it('finds a picture under its own name', () => {
  expect(gifAddress('cat_1.gif', { of: 'gif', pass: 'a-b_c' })).toBe('/api/v1/gifs/file/cat_1.gif?pass=a-b_c');
  expect(gifAddress('cat_1.gif', { of: 'still', pass: 'a&b' })).toBe('/api/v1/gifs/still/cat_1.gif?pass=a%26b');
});
