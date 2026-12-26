import { act, fireEvent, screen, within } from '@testing-library/react';
import { article, openGroups, settled } from '@/testing/app';
import { group, message, stubServer, text, you } from '@/testing/groups-server';
import { layMessages } from '@/testing/message-list';
import { press } from '@/testing/press';

const target = { groupId: 'g', channelId: 't' };
const crew = (unread: number) => group({ channels: [text('t', 'general', { unread })] });
/** Messages by their number, thirty at a time like the server does it. */
const part = (from: number, unread: number) => Array.from({ length: 30 }, (_, index) => from + index)
  .map(n => message('m' + n, { body: 'Message ' + n, sentAt: 1_790_000_000 + n, unread: n >= unread }));

/** Every observer of something on screen, by what it looks at. */
let sights: Map<Element, (entry: Partial<IntersectionObserverEntry>) => void>;
beforeEach(() => {
  stubServer();
  sights = new Map();
  vi.stubGlobal('IntersectionObserver', class {
    constructor(private readonly tell: (entries: unknown[]) => void) {}
    observe(node: Element) { sights.set(node, entry => this.tell([entry])); }
    disconnect() {}
  });
});
afterEach(() => vi.unstubAllGlobals());

const line = () => screen.getByRole('separator', { name: 'New messages' });
const above = () => act(() => sights.get(line())!({ isIntersecting: false, boundingClientRect: new DOMRect(0, -900), rootBounds: new DOMRect() }));
const seen = () => act(() => sights.get(line())!({ isIntersecting: true }));
const up = () => screen.queryByRole('button', { name: /new messages?, go to the first$/ });

it('reads back for the first new message before anything counts as read, and leads there', async () => {
  layMessages();
  const { socket } = await openGroups(crew(48));
  socket.page(part(60, 42), { hasOlder: true });
  expect(socket.request.command).toEqual({ type: 'history', ...target, before: 'm60' });
  above();
  expect(up()).toBeNull();
  socket.page(part(30, 42), { hasOlder: true });
  // It is known now, and nothing further up is asked for.
  expect(socket.commands.filter(({ type }) => type === 'history')).toHaveLength(2);
  expect(line().closest('li')).toContainElement(article('Message 42'));
  above();
  expect(up()).toHaveTextContent('48 new messages');
  press(up()!);
  expect(article('Message 42')).toHaveAttribute('data-found');
  seen();
  expect(up()).toBeNull();
  // Reading on from there is no reason to be sent back.
  above();
  expect(up()).toBeNull();
});

it('goes on writing after a button that goes away with its press', async () => {
  layMessages();
  const { socket } = await openGroups(crew(0));
  socket.page(part(30, 99), { hasOlder: true });
  const box = screen.getByRole('textbox', { name: 'Message #general' });
  fireEvent.keyDown(box, { key: 'PageUp' });
  press(screen.getByRole('button', { name: 'Jump to latest' }));
  expect(screen.queryByRole('button', { name: 'Jump to latest' })).toBeNull();
  expect(box).toHaveFocus();
});

it('says that a message was deleted under someone who looks for a reaction, and takes the rest of the word for nothing', async () => {
  const page = (activity: number) => group({ channels: [text('t', 'general', { activity })] });
  const say = (body: string) => message(body, { body, emojiReactions: [] });
  const { socket } = await openGroups(page(1));
  socket.page([say('One'), say('Two'), say('Three')], { activity: 1 });
  press(within(article('Two')).getByRole('button', { name: 'Add reaction' }));
  const search = screen.getByRole('searchbox', { name: 'Search emoji' });
  fireEvent.keyDown(search, { key: 'c' });
  vi.useFakeTimers();
  onTestFinished(() => { vi.useRealTimers(); });
  socket.push(page(2));
  act(() => { vi.advanceTimersByTime(1_000); });
  expect(socket.request.command).toMatchObject({ type: 'history' });
  fireEvent.keyDown(search, { key: 'r' });
  socket.page([say('One'), say('Three')], { activity: 2 });
  await settled();
  expect(screen.queryByRole('dialog')).toBeNull();
  // On screen, and for a screen reader.
  const words = 'That message was deleted.';
  expect(screen.getAllByText(words)).toHaveLength(2);
  const box = screen.getByRole('textbox', { name: 'Message #general' });
  fireEvent.keyDown(document.body, { key: 'y' });
  expect(box).not.toHaveFocus();
  act(() => { vi.advanceTimersByTime(5_000); });
  // Only what is read out stays in the page.
  expect(screen.getAllByText(words)).toHaveLength(1);
  fireEvent.keyDown(document.body, { key: 'h' });
  expect(box).toHaveFocus();
});

it('knows whether the pointer or the keyboard went to a message last, because only one of them shows tools', async () => {
  const { socket } = await openGroups(crew(0));
  socket.page([message('a', { body: 'One' }), message('b', { body: 'Two' })]);
  const list = screen.getByRole('list', { name: 'Messages' });
  const move = (over: Element, pointerType = 'mouse') => fireEvent.pointerMove(over, { pointerType });
  // A finger points at nothing.
  move(article('One'), 'touch');
  expect(list).not.toHaveAttribute('data-pointed');
  move(article('One'));
  expect(list).toHaveAttribute('data-pointed');
  fireEvent.keyDown(article('Two'), { key: 'ArrowUp' });
  expect(list).not.toHaveAttribute('data-pointed');
  move(article('One'));
  expect(list).toHaveAttribute('data-pointed');
  move(list);
  expect(list).not.toHaveAttribute('data-pointed');
  move(article('One'));
  fireEvent.pointerLeave(list, { pointerType: 'mouse' });
  expect(list).not.toHaveAttribute('data-pointed');
});

it('says nothing about new messages that begin on screen, or to someone who writes', async () => {
  const { socket } = await openGroups(crew(2));
  const messages = [message('a', { author: you, body: 'Mine' }), message('b', { body: 'New one', unread: true }), message('c', { body: 'New two', unread: true })];
  socket.page(messages);
  seen();
  expect(up()).toBeNull();
  expect(within(line().closest('li')!).getByRole('article')).toBe(article('New one'));
});
