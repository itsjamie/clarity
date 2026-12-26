import { act, fireEvent, screen, within } from '@testing-library/react';
import type { ChannelMessage, GroupSnapshot } from '@/generated/protocol';
import { saveAppSettings } from '@/lib/settings/app-settings';
import { openGroups, pick } from '@/testing/app';
import { direct, group, mara, member, message, stubServer, text, you } from '@/testing/groups-server';
import { setMedia, TOUCH } from '@/testing/media';
import { press } from '@/testing/press';

const link = 'https://media.gifsnap.com/gifs/klipy_1.gif#498x281-Happy-cat-waves';
const bare = 'https://media.gifsnap.com/gifs/b-2.webp';
const file = '/api/v1/gifs/file/klipy_1.gif?pass=p';
const still = '/api/v1/gifs/still/klipy_1.gif?pass=p';
const crew = (gifs: string | undefined = 'p') => group({ gifs, members: [member(you, { role: 'owner' }), member(mara, { name: 'Mara' })] });

const cat = () => screen.getByRole('button', { name: /^GIF: Happy cat waves, /u });
const image = () => cat().querySelector('img');
const address = () => image()?.getAttribute('src');
/** What the browser says about the image. */
const load = () => fireEvent.load(image()!);
const fail = () => fireEvent.error(image()!);

/** What each observer looks at, with the ones that see farther first. */
let watching: ((entries: { isIntersecting: boolean }[]) => void)[];
const sight = (place: 'far' | 'near' | 'seen') => act(() => watching.forEach((tell, index) =>
  tell([{ isIntersecting: index % 2 ? place === 'seen' : place !== 'far' }])));
let inFront: boolean;
const front = (now: boolean) => act(() => {
  inFront = now;
  window.dispatchEvent(new Event(now ? 'focus' : 'blur'));
});

async function open(messages: Partial<ChannelMessage>[], crew: GroupSnapshot) {
  const { socket } = await openGroups(crew);
  socket.page(messages.map((more, index) => message('m' + index, more)));
  return socket;
}

beforeEach(() => {
  stubServer();
  watching = [];
  inFront = true;
  vi.spyOn(document, 'hasFocus').mockImplementation(() => inFront);
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  vi.stubGlobal('IntersectionObserver', class {
    constructor(private readonly tell: (entries: { isIntersecting: boolean }[]) => void) {}
    observe(node: Element) { if (node.matches('.gif')) watching.push(this.tell); }
    disconnect() {}
  });
});
afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
});

it('has its place from the start, and plays by itself while someone can see it', async () => {
  await open([{ body: link }], crew());
  const place = cat().parentElement!;
  expect(place.style.getPropertyValue('--width')).toBe('498');
  expect(place.style.getPropertyValue('--height')).toBe('281');
  expect(cat()).toHaveAccessibleName('GIF: Happy cat waves, playing');
  sight('far');
  expect(image()).toBeNull();
  // It is here when it comes into view, and stands until then.
  sight('near');
  expect(address()).toBe(file);
  load();
  expect(image()).toBeNull();
  sight('seen');
  load();
  expect(image()).toHaveAttribute('data-shown');
  // Nobody looks, so nothing runs.
  front(false);
  expect(image()).toBeNull();
  expect(cat().querySelector('canvas')).toHaveAttribute('data-shown');
  expect(cat()).toHaveAccessibleName('GIF: Happy cat waves, playing');
  expect(within(cat()).queryByText('GIF')).toBeNull();
  front(true);
  expect(address()).toBe(file);
  sight('far');
  expect(cat()).toBeEmptyDOMElement();
});

it('plays on a phone also while its keyboard or another part of the browser has the focus', async () => {
  setMedia(TOUCH);
  await open([{ body: link }], crew());
  sight('seen');
  load();
  front(false);
  expect(image()).toHaveAttribute('data-shown');
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
  onTestFinished(() => { visibility.mockRestore(); });
  act(() => { document.dispatchEvent(new Event('visibilitychange')); });
  expect(image()).toBeNull();
});

it('stops and starts with a press', async () => {
  await open([{ body: link }], crew());
  sight('seen');
  load();
  press(cat());
  expect(cat()).toHaveAccessibleName('GIF: Happy cat waves, stopped');
  expect(within(cat()).getByText('GIF')).toBeVisible();
  expect(image()).toBeNull();
  // It stays like that, also after a look elsewhere.
  sight('far');
  sight('seen');
  load();
  expect(image()).toBeNull();
  press(cat());
  expect(cat()).toHaveAccessibleName('GIF: Happy cat waves, playing');
  load();
  expect(image()).toHaveAttribute('data-shown');
  expect(within(cat()).queryByText('GIF')).toBeNull();
});

it.each([
  ['the system asks for less motion', () => setMedia('(prefers-reduced-motion: reduce)')],
  ['the browser saves data', () => {
    Object.defineProperty(navigator, 'connection', { configurable: true, value: { saveData: true } });
    onTestFinished(() => { Reflect.deleteProperty(navigator, 'connection'); });
  }],
  ['the settings say so', () => saveAppSettings({ playGifs: false })],
])('stands from the start when %s, and plays after a press', async (_, arrange) => {
  arrange();
  await open([{ body: link }], crew());
  sight('seen');
  expect(cat()).toHaveAccessibleName('GIF: Happy cat waves, stopped');
  expect(within(cat()).getByText('GIF')).toBeVisible();
  // The small picture is enough.
  expect(address()).toBe(still);
  load();
  expect(image()).toBeNull();
  press(cat());
  expect(address()).toBe(file);
  load();
  expect(cat()).toHaveAccessibleName('GIF: Happy cat waves, playing');
  expect(image()).toHaveAttribute('data-shown');
});

it('stands at once when another tab turns it off in the settings', async () => {
  await open([{ body: link }], crew());
  sight('seen');
  load();
  saveAppSettings({ playGifs: false });
  act(() => { window.dispatchEvent(new StorageEvent('storage')); });
  expect(cat()).toHaveAccessibleName('GIF: Happy cat waves, stopped');
  expect(image()).toBeNull();
});

it('says that one does not load, and tries again', async () => {
  await open([{ body: link }], crew());
  sight('seen');
  fail();
  const gone = screen.getByRole('group', { name: 'GIF: Happy cat waves' });
  expect(gone).toHaveTextContent('This GIF is gone or can’t be loaded');
  // The place stays as large as it was.
  expect(gone.parentElement!.style.getPropertyValue('--height')).toBe('281');
  press(within(gone).getByRole('button', { name: 'Try again' }));
  expect(address()).toBe(file);
  load();
  expect(image()).toHaveAttribute('data-shown');
});

it('comes back by itself after trouble that passes, and stands still until then', async () => {
  vi.useFakeTimers();
  onTestFinished(() => { vi.useRealTimers(); });
  const server = vi.fn<typeof fetch>(() => Promise.resolve(new Response(null, { status: 503 })));
  vi.stubGlobal('fetch', server);
  await open([{ body: link }], crew());
  sight('seen');
  fail();
  const again = screen.getByRole('button', { name: 'Try again' });
  const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  await wait(15_000);
  // Only a question, because the picture can be large.
  expect(server).toHaveBeenLastCalledWith(file, expect.objectContaining({ method: 'HEAD' }));
  expect(again).toBeVisible();
  server.mockResolvedValue(new Response(null));
  await wait(30_000);
  expect(server).toHaveBeenCalledTimes(2);
  expect(again).not.toBeInTheDocument();
  expect(address()).toBe(file);
});

it('loads one that failed again when it comes back into view', async () => {
  await open([{ body: link }], crew());
  sight('seen');
  fail();
  sight('far');
  expect(screen.queryByRole('button', { name: 'Try again' })).toBeNull();
  sight('seen');
  expect(address()).toBe(file);
});

it('stops loading when it goes out of sight, so what is in view need not wait', async () => {
  await open([{ body: link }], crew());
  sight('seen');
  const left = image();
  sight('far');
  expect(left).not.toHaveAttribute('src');
});

it('loads nothing while the conversation flies past', async () => {
  await open([{ body: link }], crew());
  sight('far');
  vi.useFakeTimers();
  onTestFinished(() => { vi.useRealTimers(); });
  const list = cat().closest('.history__scroll')!;
  for (const top of [2000, 1500, 1000]) {
    vi.advanceTimersByTime(16);
    list.scrollTop = top;
    fireEvent.scroll(list);
  }
  sight('seen');
  expect(image()).toBeNull();
  act(() => { vi.advanceTimersByTime(100); });
  expect(address()).toBe(file);
});

it('goes on after the server started again, and loads nothing twice', async () => {
  const socket = await open([{ body: link }, { body: 'Look: ' + bare }], crew());
  sight('seen');
  load();
  const shown = image();
  const other = () => screen.queryByRole('button', { name: 'GIF, playing' });
  fireEvent.error(other()!.querySelector('img')!);
  expect(other()).toBeNull();
  // The new pass comes with the groups.
  socket.push(crew('q'));
  expect(image()).toBe(shown);
  expect(address()).toBe(file);
  expect(other()!.querySelector('img')).toHaveAttribute('src', '/api/v1/gifs/file/b-2.webp?pass=q');
});

it('starts anew when an edit puts another GIF in its place', async () => {
  const socket = await open([{ body: link }], crew());
  sight('seen');
  load();
  press(cat());
  const drawing = cat().querySelector('canvas');
  expect(drawing).toHaveAttribute('data-shown');
  socket.push({ ...crew(), channels: [text('t', 'general', { unread: 1 })] });
  socket.page([message('m0', { body: bare, revision: 2 })]);
  // Nobody stopped this one, and it shows nothing of the other.
  const other = screen.getByRole('button', { name: 'GIF, playing' });
  expect(other).not.toContainElement(drawing);
  expect(other.querySelector('img')).toHaveAttribute('src', '/api/v1/gifs/file/b-2.webp?pass=p');
});

it('is a button that opens it when the server has no GIFs', async () => {
  await open([{ body: 'Look: ' + link }], group());
  expect(screen.getByRole('link', { name: 'Open GIF' })).toHaveAttribute('href', link);
  expect(screen.queryByRole('button', { name: /GIF/u })).toBeNull();
});

it('works the same in a direct conversation, also when that is over', async () => {
  const dm = (state: 'active' | 'archived') => direct(mara, state, { gifs: 'p', direct: { peer: mara, name: 'Mara', state } });
  const { socket, router } = await openGroups(crew(), dm('active'));
  socket.page([]);
  act(() => { void router.navigate('/'); });
  press(within(screen.getByRole('navigation', { name: 'Home' })).getAllByRole('button', { name: /^Mara/u })[0]!);
  socket.page([message('m', { body: link })]);
  sight('seen');
  expect(address()).toBe(file);
  expect(screen.getByRole('button', { name: 'Add a GIF' })).toBeVisible();
  watching = [];
  socket.push(crew(), dm('archived'));
  press(screen.getByRole('button', { name: 'Read messages' }));
  socket.page([message('m', { body: link })]);
  sight('seen');
  expect(address()).toBe(file);
  expect(screen.queryByRole('button', { name: 'Add a GIF' })).toBeNull();
});

it('is called a GIF wherever there is no picture of it', async () => {
  const messages = [
    message('a', { body: link }),
    // The server cuts long ones off, wherever that is.
    message('b', { body: 'Nice', reply: { kind: 'visible', author: mara, excerpt: 'Look: ' + link.slice(0, -4) + '…' } }),
  ];
  const socket = await open(messages, crew());
  expect(screen.getByRole('button', { name: /^Reply to/u })).toHaveTextContent('Reply to Mara Look: GIF: Happy cat w…');
  press(within(cat().closest<HTMLElement>('[role="article"]')!).getByRole('button', { name: 'Reply' }));
  expect(screen.getByText(/^Replying to/u).textContent).toBe('Replying to Mara: GIF: Happy cat waves');
  // What a screen reader hears when one arrives.
  socket.push({ ...crew(), channels: [text('t', 'general', { unread: 1 })] });
  socket.page([...messages, message('c', { body: bare })]);
  expect(screen.getByText('Mara: GIF')).toBeInTheDocument();
  expect(document.body).not.toHaveTextContent('gifsnap.com');
});

it('has its link in the menu, and no text to copy when there is none', async () => {
  const copied = vi.fn(() => Promise.resolve());
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: copied } });
  onTestFinished(() => { Reflect.deleteProperty(navigator, 'clipboard'); });
  await open([{ body: link }, { body: 'Look: ' + bare }], crew());
  const more = (name: RegExp) => within(screen.getByRole('button', { name }).closest<HTMLElement>('[role="article"]')!).getByRole('button', { name: 'More actions' });
  press(more(/^GIF: Happy cat waves, /u));
  expect(screen.queryByRole('menuitem', { name: 'Copy text' })).toBeNull();
  press(screen.getByRole('menuitem', { name: 'Copy link' }));
  expect(copied).toHaveBeenLastCalledWith(link);
  pick('Copy text', more(/^GIF, playing$/u));
  expect(copied).toHaveBeenLastCalledWith('Look: ' + bare);
});
