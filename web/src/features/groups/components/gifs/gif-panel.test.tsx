import { act, fireEvent, screen, within } from '@testing-library/react';
import type { Gif, GifPage, GroupSnapshot } from '@/generated/protocol';
import { openGroups, settled } from '@/testing/app';
import { group, GroupsSocket, mara, member, message, stubServer, you } from '@/testing/groups-server';
import { setMedia, TOUCH } from '@/testing/media';
import { press } from '@/testing/press';

const crew = (gifs: string | undefined = 'p') => group({ gifs, members: [member(you, { role: 'owner' }), member(mara, { name: 'Mara' })] });
const gif = (title: string, more: Partial<Gif> = {}): Gif => ({ name: title.replaceAll(' ', '-') + '.gif', title, width: 200, height: 100, still: true, ...more });
const many = (word: string) => Array.from({ length: 24 }, (_, index) => gif(word + ' ' + index));

/** What the panel asked the server. The test answers the last one. */
let asked: { search: { pass: string; query: string; page: number }; answer: (response: Response) => void; signal: AbortSignal }[];
const answerTo = (request: typeof asked[number], page: GifPage | number) => act(async () => {
  request.answer(typeof page === 'number' ? new Response('{}', { status: page }) : new Response(JSON.stringify(page)));
  await vi.advanceTimersByTimeAsync(0);
});
const answer = (page: GifPage | number) => answerTo(asked.at(-1)!, page);
const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

const opener = () => screen.queryByRole('button', { name: 'Add a GIF' });
const panel = () => screen.queryByRole('dialog', { name: 'GIFs' });
const search = () => screen.getByRole<HTMLInputElement>('searchbox', { name: 'Search GIFs' });
const type = (text: string) => fireEvent.change(search(), { target: { value: text } });
const tile = (title: string) => screen.getByRole('button', { name: 'GIF: ' + title });
const tiles = () => within(panel()!).queryAllByRole('button', { name: /^GIF/u }).map(({ ariaLabel }) => ariaLabel!.slice(5));
const waiting = () => panel()!.querySelectorAll('.gif-tile--blank').length;
const box = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Message #general' });
/** A browser presses the button that has the focus, when nobody prevents it. */
const enter = (repeat = false) => {
  const target = document.activeElement!;
  if (fireEvent.keyDown(target, { key: 'Enter', repeat }) && target.matches('button')) fireEvent.click(target);
};

let socket: Awaited<ReturnType<typeof openGroups>>['socket'];
const posts = () => socket.commands.filter(({ type }) => type === 'postMessage');
async function open(crew: GroupSnapshot) {
  ({ socket } = await openGroups(crew));
  socket.page([message('m', { body: 'Who has the boat?' })]);
}
async function openPanel() {
  await open(crew());
  press(opener()!);
}

beforeEach(() => {
  stubServer();
  vi.useFakeTimers();
  asked = [];
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  vi.spyOn(document, 'hasFocus').mockReturnValue(true);
  vi.stubGlobal('fetch', (_: string, { body, signal }: { body: string; signal: AbortSignal }) => new Promise<Response>((resolve, reject) => {
    asked.push({ search: JSON.parse(body) as typeof asked[number]['search'], answer: resolve, signal });
    signal.addEventListener('abort', () => reject(new DOMException('gone', 'AbortError')));
  }));
});
afterEach(() => {
  // A press is over for the next test.
  act(() => { vi.runOnlyPendingTimers(); });
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('is there only while the server has GIFs', async () => {
  await open(group());
  expect(opener()).toBeNull();
  socket.push(crew());
  press(opener()!);
  expect(search()).toHaveFocus();
  socket.push(group());
  expect(panel()).toBeNull();
  expect(opener()).toBeNull();
});

it('shows what is popular, and then what someone searches for', async () => {
  await openPanel();
  expect(asked.map(({ search }) => search)).toEqual([{ pass: 'p', query: '', page: 1 }]);
  expect(screen.getByRole('heading', { name: 'Trending' })).toBeVisible();
  expect(waiting()).toBeGreaterThan(0);
  await answer({ gifs: [gif('Dog waves'), gif('', { name: 'b.webp' })] });
  expect(tiles()).toEqual(['Dog waves', '']);
  expect(waiting()).toBe(0);
  // Old results do not stand under new words, and every key starts the wait again.
  type('c');
  expect(tiles()).toEqual([]);
  expect(waiting()).toBeGreaterThan(0);
  expect(screen.queryByRole('heading', { name: 'Trending' })).toBeNull();
  await wait(299);
  type('cat ');
  await wait(299);
  expect(asked).toHaveLength(1);
  await wait(1);
  expect(asked.at(-1)!.search).toEqual({ pass: 'p', query: 'cat', page: 1 });
  await answer({ gifs: [gif('Cat waves')] });
  expect(tiles()).toEqual(['Cat waves']);
  expect(within(panel()!).getByRole('status')).toHaveTextContent('GIFs for cat');
});

it('drops the answer to an older search', async () => {
  await openPanel();
  type('cat');
  await wait(300);
  const cat = asked.at(-1)!;
  type('dog');
  await wait(300);
  expect(cat.signal.aborted).toBe(true);
  await answerTo(cat, { gifs: [gif('Cat waves')] });
  expect(tiles()).toEqual([]);
  await answer({ gifs: [gif('Dog waves')] });
  expect(tiles()).toEqual(['Dog waves']);
});

it('sends the one that is pressed at once, with the reply, and leaves the text alone', async () => {
  await open(crew());
  fireEvent.change(box(), { target: { value: 'Not yet' } });
  press(within(screen.getByRole('article')).getByRole('button', { name: 'Reply' }));
  press(opener()!);
  await answer({ gifs: [gif('Cat waves', { width: 498, height: 281 })] });
  press(tile('Cat waves'));
  expect(posts()).toEqual([expect.objectContaining({
    body: 'https://media.gifsnap.com/gifs/Cat-waves.gif#498x281-Cat-waves', replyTo: { id: 'm', revision: 0 },
  })]);
  expect(panel()).toBeNull();
  expect(box()).toHaveValue('Not yet');
  expect(box()).toHaveFocus();
  expect(screen.queryByText(/^Replying to/u)).toBeNull();
  // It is there before the server has it.
  expect(screen.getByRole('button', { name: 'GIF: Cat waves, playing' })).toBeVisible();
});

it('sends one GIF and nothing else, however often someone presses', async () => {
  await open(crew());
  fireEvent.change(box(), { target: { value: 'Not yet' } });
  press(opener()!);
  await answer({ gifs: [gif('Cat waves')] });
  act(() => tile('Cat waves').focus());
  enter();
  expect(box()).toHaveFocus();
  // The second one lands in the message box.
  enter();
  enter(true);
  expect(posts()).toHaveLength(1);
  expect(box()).toHaveValue('Not yet');
  await wait(400);
  enter();
  expect(box()).toHaveValue('');
});

it('keeps one that a lost connection held up, and sends it as the same message', async () => {
  await open(crew());
  fireEvent.change(box(), { target: { value: 'Not yet' } });
  press(opener()!);
  await answer({ gifs: [gif('Cat waves')] });
  press(tile('Cat waves'));
  const sent = posts();
  act(() => socket.close());
  await settled();
  expect(screen.getByRole('alert')).toHaveTextContent('Not sent. The connection was lost.');
  await wait(10_000);
  socket = GroupsSocket.last;
  await socket.signIn();
  socket.roster(crew('q'));
  socket.page([message('m', { body: 'Who has the boat?' })]);
  expect(posts()).toEqual([]);
  press(screen.getByRole('button', { name: 'Try again' }));
  expect(posts()).toEqual(sent);
  expect(box()).toHaveValue('Not yet');
  expect(box()).toHaveFocus();
});

it('leads from the search to the first GIF with Enter, and sends only what someone chose', async () => {
  await openPanel();
  await answer({ gifs: [gif('Popular')] });
  type('cat');
  // Nobody has to wait for the search.
  enter();
  expect(asked.at(-1)!.search).toMatchObject({ query: 'cat' });
  enter();
  expect(asked).toHaveLength(2);
  expect(search()).toHaveFocus();
  await answer({ gifs: [gif('Cat waves'), gif('Cat sleeps')] });
  enter();
  expect(tile('Cat waves')).toHaveFocus();
  // Pressed twice, or for long.
  enter();
  await wait(400);
  enter(true);
  expect(posts()).toEqual([]);
  enter();
  expect(posts()).toEqual([expect.objectContaining({ body: 'https://media.gifsnap.com/gifs/Cat-waves.gif#200x100-Cat-waves' })]);
});

it('puts the keyboard of a phone away with its Search key, and sends nothing', async () => {
  await open(crew());
  setMedia(TOUCH);
  press(opener()!);
  act(() => search().focus());
  type('cat');
  enter();
  expect(asked.at(-1)!.search).toMatchObject({ query: 'cat' });
  expect(panel()).toHaveFocus();
  await answer({ gifs: [gif('Cat waves')] });
  act(() => search().focus());
  enter();
  expect(panel()).toHaveFocus();
  expect(posts()).toEqual([]);
});

it('offers no GIF while the answered message is gone, as nothing can go out', async () => {
  await open(crew());
  press(within(screen.getByRole('article')).getByRole('button', { name: 'Reply' }));
  press(opener()!);
  await answer({ gifs: [gif('Cat waves')] });
  socket.push({ ...crew(), channels: crew().channels.map(channel => ({ ...channel, unread: 1 })) });
  socket.page([message('n', { body: 'Other' })]);
  expect(panel()).toBeNull();
  expect(opener()).toBeNull();
  expect(screen.getByText('The message you’re answering changed or is gone.')).toBeVisible();
  press(screen.getByRole('button', { name: 'Cancel reply' }));
  expect(opener()).toBeVisible();
});

it('leaves the keyboard of a touch screen down', async () => {
  await open(crew());
  setMedia(TOUCH);
  press(opener()!);
  expect(panel()).toHaveFocus();
  await answer({ gifs: [gif('Cat waves')] });
  press(tile('Cat waves'));
  expect(posts()).toHaveLength(1);
  expect(opener()).toHaveFocus();
});

it('says that there is nothing, that it did not work, and that there were too many searches', async () => {
  await openPanel();
  const says = () => within(panel()!).getByRole('status').textContent;
  await answer(503);
  expect(says()).toBe('GIFs can’t be loaded right now.Try again');
  press(screen.getByRole('button', { name: 'Try again' }));
  expect(waiting()).toBeGreaterThan(0);
  // The button is gone, and the keys still work.
  expect(panel()).toHaveFocus();
  await answer({ gifs: [] });
  expect(says()).toBe('There are no GIFs right now.');
  type(' xyz  1 ');
  await wait(300);
  await answer({ gifs: [] });
  expect(says()).toBe('No GIFs for “xyz 1”.');
  type('cat');
  await wait(300);
  await answer(429);
  expect(says()).toBe('Too many searches. Wait a moment.');
  // It goes on by itself, and nobody makes that worse. Meanwhile nothing flickers or is said again.
  const note = within(panel()!).getByRole('status').firstChild;
  const before = asked.length;
  await wait(4999);
  expect(asked).toHaveLength(before);
  await wait(1);
  expect(asked).toHaveLength(before + 1);
  expect(waiting()).toBe(0);
  await answer(429);
  expect(within(panel()!).getByRole('status').firstChild).toBe(note);
  await wait(5000);
  await answer({ gifs: [gif('Cat waves')] });
  expect(tiles()).toEqual(['Cat waves']);
});

it('asks again with the pass of a server that started again', async () => {
  await openPanel();
  await answer(403);
  socket.push(crew('q'));
  expect(asked.at(-1)!.search).toEqual({ pass: 'q', query: '', page: 1 });
  // One that is still under way goes on there too.
  socket.push(crew('r'));
  expect(asked.map(({ signal }) => signal.aborted)).toEqual([true, true, false]);
  await answer({ gifs: [gif('Dog waves')] });
  expect(tiles()).toEqual(['Dog waves']);
});

it('gets the next page before someone is at the end', async () => {
  await openPanel();
  await answer({ gifs: many('Dog'), next: 2 });
  const list = panel()!.querySelector('.ui-picker__list')!;
  const scroll = (top: number) => act(() => {
    list.scrollTop = top;
    fireEvent.scroll(list);
  });
  // Twelve rows of 84 pixels, and 400 of them on screen.
  expect(asked).toHaveLength(2);
  await answer({ gifs: [gif('Dog 23'), ...many('Cat')], next: 3 });
  expect(asked).toHaveLength(2);
  scroll(700);
  expect(asked).toHaveLength(2);
  scroll(900);
  expect(asked.at(-1)!.search).toEqual({ pass: 'p', query: '', page: 3 });
  expect(waiting()).toBeGreaterThan(0);
  await answer(503);
  expect(within(panel()!).getByRole('status')).toHaveTextContent('GIFs can’t be loaded right now.');
  // What was there stays.
  expect(tiles()).toContain('Cat 0');
  press(screen.getByRole('button', { name: 'Try again' }));
  expect(asked.at(-1)!.search.page).toBe(3);
  await answer({ gifs: [gif('Last')] });
  scroll(1400);
  expect(tiles().at(-1)).toBe('Last');
  expect(asked).toHaveLength(4);
});

it('says once whose GIFs these are, and only when there are some', async () => {
  await openPanel();
  type('cat');
  await wait(300);
  const note = within(panel()!).getByRole('status');
  await answer({ gifs: [], next: 2 });
  expect(note).toBeEmptyDOMElement();
  await answer({ gifs: many('Cat'), next: 3 });
  const said = note.firstChild;
  expect(said).toHaveTextContent('GIFs for cat');
  expect(asked.at(-1)!.search.page).toBe(3);
  await answer({ gifs: many('Large cat') });
  expect(note.firstChild).toBe(said);
});

it('loads nothing for what someone only scrolls past', async () => {
  await openPanel();
  await answer({ gifs: many('Dog') });
  const list = panel()!.querySelector('.ui-picker__list')!;
  for (const top of [40, 240, 440]) {
    await wait(16);
    list.scrollTop = top;
    fireEvent.scroll(list);
  }
  expect(tile('Dog 0').querySelector('img')).not.toBeNull();
  expect(tile('Dog 23')).toBeEmptyDOMElement();
  await wait(100);
  expect(tile('Dog 23').querySelector('img')).not.toBeNull();
});

it('stops asking for more when page after page brings nothing', async () => {
  await openPanel();
  for (let page = 2; page <= 5; page++) await answer({ gifs: [], next: page });
  expect(asked).toHaveLength(3);
  expect(within(panel()!).getByRole('status')).toHaveTextContent('There are no GIFs right now.');
});

it('moves what someone points at, and by itself only what has no still, four at most', async () => {
  await openPanel();
  await answer({ gifs: [gif('Dog waves'), ...Array.from({ length: 6 }, (_, index) => gif('Bare ' + index, { still: false }))] });
  const moving = () => within(panel()!).getAllByRole('button', { name: /^GIF/u }).filter(tile => tile.querySelector('img[data-shown]')).map(({ ariaLabel }) => ariaLabel!.slice(5));
  const address = (title: string) => tile(title).querySelector('img')?.getAttribute('src');
  expect(moving()).toEqual(['Bare 0', 'Bare 1', 'Bare 2', 'Bare 3']);
  expect(address('Dog waves')).toBe('/api/v1/gifs/still/Dog-waves.gif?pass=p');
  // The rest shows its first picture.
  expect(address('Bare 5')).toBe('/api/v1/gifs/file/Bare-5.gif?pass=p');
  fireEvent.load(tile('Dog waves').querySelector('img')!);
  fireEvent.pointerOver(tile('Dog waves'), { pointerType: 'mouse' });
  // On its way to somewhere else.
  await wait(100);
  expect(address('Dog waves')).toBeUndefined();
  await wait(20);
  expect(address('Dog waves')).toBe('/api/v1/gifs/file/Dog-waves.gif?pass=p');
  fireEvent.load(tile('Dog waves').querySelector('img')!);
  expect(moving()).toEqual(['Dog waves', 'Bare 0', 'Bare 1', 'Bare 2']);
});

it('tries a GIF again that did not load, and does not send what nobody can see', async () => {
  await openPanel();
  await answer({ gifs: [gif('Dog waves', { still: false })] });
  fireEvent.error(tile('Dog waves').querySelector('img')!);
  press(screen.getByRole('button', { name: 'GIF: Dog waves, can’t be loaded. Try again' }));
  expect(posts()).toEqual([]);
  expect(tile('Dog waves').querySelector('img')).not.toBeNull();
});
