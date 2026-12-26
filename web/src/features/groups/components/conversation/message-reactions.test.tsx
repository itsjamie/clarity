import { act, fireEvent, screen, within } from '@testing-library/react';
import { article, openAt, openGroups, settled } from '@/testing/app';
import type { ChannelMessage } from '@/generated/protocol';
import { dan, direct, group, mara, member, message, stubServer, you } from '@/testing/groups-server';
import { loadAppSettings, saveAppSettings } from '@/lib/settings/app-settings';
import { press } from '@/testing/press';

const crew = group({ members: [member(you, { role: 'owner' }), member(mara, { name: 'Mara' }), member(dan, { name: 'Dan' })] });
const hello = (...reactions: NonNullable<ChannelMessage['emojiReactions']>) => message('m', { body: 'Hello', emojiReactions: reactions });
const here = () => within(article('Hello'));
const tools = () => within(here().getByRole('group', { name: 'Message actions' }));
const namesOf = (items: HTMLElement[]) => items.map(item => item.getAttribute('aria-label') ?? item.textContent);
/** The reactions under the message, without the button after them. */
const chips = () => {
  const list = here().queryByRole('list', { name: 'Reactions' });
  return list ? within(list).getAllByRole('button').slice(0, -1) : [];
};
const chip = (name: RegExp) => within(here().getByRole('list', { name: 'Reactions' })).getByRole('button', { name });
const panel = () => within(screen.getByRole('dialog', { name: 'Reactions' }));
/** Opens the panel beside the message and picks one with exactly this name. */
const add = (name: string) => {
  press(tools().getByRole('button', { name: 'Add reaction' }));
  fireEvent.change(panel().getByRole('searchbox'), { target: { value: name } });
  press(panel().getAllByRole('button', { name })[0]!);
};

beforeEach(() => {
  localStorage.clear();
  stubServer();
});

it('reacts with one press beside the message, and counts it before the server has it', async () => {
  const { socket } = await openGroups(crew);
  socket.page([hello({ emoji: '🐻', by: [mara] })]);
  expect(namesOf(tools().getAllByRole('button'))).toEqual(['Thumbs up', 'Red heart', 'Face with tears of joy', 'Add reaction', 'Reply', 'More actions']);
  press(tools().getByRole('button', { name: 'Red heart' }));
  expect(socket.request.command).toEqual({ type: 'react', groupId: 'g', channelId: 't', messageId: 'm', emoji: '❤️', active: true });
  expect(namesOf(chips())).toEqual(['Bear, 1: Mara', 'Red heart, 1: you']);
  expect(chip(/^Red heart/)).toHaveAttribute('data-pending');
  expect(tools().getByRole('button', { name: 'Red heart' })).toHaveAttribute('aria-pressed', 'true');
  socket.page([hello({ emoji: '🐻', by: [mara] }, { emoji: '❤️', by: [you] })]);
  await settled();
  expect(chip(/^Red heart/)).not.toHaveAttribute('data-pending');
  expect(loadAppSettings().recentEmoji).toEqual(['❤️']);
});

it('reacts with any emoji, and leads back to where someone opened the panel', async () => {
  const { socket } = await openGroups(crew);
  socket.page([hello()]);
  add('Rocket');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(tools().getByRole('button', { name: 'Add reaction' })).toHaveFocus();
  expect(socket.request.command).toMatchObject({ type: 'react', emoji: '🚀', active: true });
  socket.page([hello({ emoji: '🚀', by: [you] })]);
  await settled();
  // The same leads to the panel under the message, where yours stand out and go again.
  press(within(here().getByRole('list', { name: 'Reactions' })).getByRole('button', { name: 'Add reaction' }));
  expect(within(panel().getByRole('group', { name: 'Recently used' })).getByRole('button', { name: 'Rocket' })).toHaveAttribute('aria-pressed', 'true');
  press(within(panel().getByRole('group', { name: 'Recently used' })).getByRole('button', { name: 'Rocket' }));
  expect(socket.request.command).toMatchObject({ type: 'react', emoji: '🚀', active: false });
});

it('reacts and changes the quick reactions also when the browser can save nothing', async () => {
  const { socket } = await openGroups(crew);
  socket.page([hello()]);
  const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new DOMException('Full', 'QuotaExceededError'); });
  onTestFinished(() => full.mockRestore());
  press(tools().getByRole('button', { name: 'Add reaction' }));
  press(panel().getByRole('button', { name: 'Edit' }));
  press(panel().getByRole('button', { name: 'Take out Red heart' }));
  press(panel().getByRole('button', { name: 'Done' }));
  press(panel().getByRole('button', { name: 'Grinning face' }));
  expect(socket.request.command).toMatchObject({ type: 'react', emoji: '😀' });
  expect(namesOf(tools().getAllByRole('button')).slice(0, 2)).toEqual(['Thumbs up', 'Face with tears of joy']);
});

it('tells a screen reader what a pick in the panel or in the menu did', async () => {
  const { socket } = await openGroups(crew);
  socket.page([hello({ emoji: '👍', by: [you] })]);
  const said = () => screen.getAllByRole('status').map(({ textContent }) => textContent).filter(Boolean);
  add('Rocket');
  expect(said()).toEqual(['Reacted with Rocket.']);
  press(tools().getByRole('button', { name: 'More actions' }));
  press(screen.getByRole('menuitemcheckbox', { name: 'Thumbs up' }));
  expect(said()).toEqual(['Took back Thumbs up.']);
});

it('ends where the last of several quick presses says', async () => {
  const { socket } = await openGroups(crew);
  const by = (...codes: string[]) => [hello({ emoji: '👍', by: codes })];
  socket.page(by(mara));
  const sent = () => socket.commands.filter(({ type }) => type === 'react').length;
  press(chip(/^Thumbs up/));
  press(chip(/^Thumbs up/));
  expect(namesOf(chips())).toEqual(['Thumbs up, 1: Mara']);
  expect(sent()).toBe(1);
  socket.page(by(mara, you));
  await settled();
  expect(socket.request.command).toMatchObject({ type: 'react', emoji: '👍', active: false });
  expect(namesOf(chips())).toEqual(['Thumbs up, 1: Mara']);
  // On and off again while that one is on its way: the server ends up with what it has then.
  press(chip(/^Thumbs up/));
  press(chip(/^Thumbs up/));
  socket.page(by(mara));
  await settled();
  expect(sent()).toBe(2);
  expect(chip(/^Thumbs up/)).not.toHaveAttribute('data-pending');
});

it('takes back what the server refused, says why, and tries again only where that helps', async () => {
  const { socket } = await openGroups(crew);
  socket.page([hello({ emoji: '👍', by: [mara, you] })]);
  press(chip(/^Thumbs up/));
  expect(namesOf(chips())).toEqual(['Thumbs up, 1: Mara']);
  socket.refuse('unavailable');
  await settled();
  expect(namesOf(chips())).toEqual(['Thumbs up, 2: you and Mara']);
  expect(here().getByRole('alert')).toHaveTextContent('Your reaction wasn’t saved. The server is busy. Try again in a moment.');
  press(here().getByRole('button', { name: 'Try again' }));
  expect(socket.request.command).toMatchObject({ type: 'react', emoji: '👍', active: false });
  socket.refuse('limitReached');
  await settled();
  expect(here().getByRole('alert')).toHaveTextContent('Your reaction wasn’t saved. 20 different reactions are the most.');
  expect(here().queryByRole('button', { name: 'Try again' })).toBeNull();
  press(here().getByRole('button', { name: 'OK' }));
  expect(here().queryByRole('alert')).toBeNull();
});

it('says who reacted, with you first, to the pointer, the keyboard and a screen reader', async () => {
  const { socket } = await openGroups(crew);
  const many = [mara, dan, you, ...Array.from({ length: 9 }, (_, index) => 'clr-FFFF-222' + index)];
  socket.page([hello({ emoji: '👍', by: [mara, you, dan] }, { emoji: '🐻', by: many })]);
  expect(chips()[0]).toHaveAccessibleName('Thumbs up, 3: you, Mara and Dan');
  expect(chips()[1]!.getAttribute('aria-label')).toMatch(/^Bear, 12: you, Mara, Dan, (?:clr-FFFF-222\d, ){4}clr-FFFF-2224 and 4 more$/);
  // As after a press of Tab.
  fireEvent.keyDown(chips()[0]!, { key: 'Tab' });
  act(() => chips()[0]!.focus());
  expect(screen.getByRole('tooltip')).toHaveTextContent('👍 You, Mara and Dan');
});

describe('while someone presses', () => {
  const bear = { emoji: '🐻', by: [mara] }, thumb = { emoji: '👍', by: [you] };
  const wait = (ms: number) => act(() => { vi.advanceTimersByTime(ms); });
  const start = async (...reactions: Parameters<typeof hello>) => {
    const { socket } = await openGroups(crew);
    socket.page([hello(...reactions)]);
    vi.useFakeTimers();
    onTestFinished(() => { vi.useRealTimers(); });
    return async (...after: Parameters<typeof hello>) => {
      socket.page([hello(...after)]);
      await settled();
    };
  };

  it('keeps a chip that nobody has anymore for a second press, and then leads on from the message', async () => {
    const answer = await start(thumb, bear);
    press(chip(/^Thumbs up/));
    await answer(bear);
    wait(999);
    // Otherwise the bear would be there now.
    expect(namesOf(chips())).toEqual(['Thumbs up, 0', 'Bear, 1: Mara']);
    press(chip(/^Thumbs up/));
    await answer(bear, thumb);
    wait(999);
    expect(namesOf(chips())).toEqual(['Thumbs up, 1: you', 'Bear, 1: Mara']);
    wait(1);
    expect(namesOf(chips())).toEqual(['Bear, 1: Mara', 'Thumbs up, 1: you']);
    press(chip(/^Thumbs up/));
    await answer(bear);
    wait(1_000);
    expect(namesOf(chips())).toEqual(['Bear, 1: Mara']);
    expect(article('Hello')).toHaveFocus();
  });

  it('keeps the only chip too, so the messages stay where they are under a second press', async () => {
    const answer = await start(thumb);
    press(tools().getByRole('button', { name: 'Thumbs up' }));
    await answer();
    expect(namesOf(chips())).toEqual(['Thumbs up, 0']);
    wait(1_000);
    expect(chips()).toEqual([]);
  });
});

it('takes no twenty-first emoji, and lets everyone join the twenty', async () => {
  const { socket } = await openGroups(crew);
  const twenty = [...'👍😀😃😄😁😆😅🤣🙂🙃😉😊😇🥰😍🤩😘😗😚😙'];
  socket.page([hello(...twenty.map(emoji => ({ emoji, by: [mara] })))]);
  const most = '20 different reactions are the most';
  for (const button of here().getAllByRole('button', { name: most })) {
    expect(button).toHaveAttribute('aria-disabled', 'true');
    press(button);
  }
  expect(screen.queryByRole('dialog')).toBeNull();
  const sent = socket.commands.length;
  // Each says why it is off.
  press(tools().getByRole('button', { name: 'Red heart. ' + most }));
  expect(socket.commands).toHaveLength(sent);
  press(tools().getByRole('button', { name: 'Thumbs up' }));
  expect(socket.request.command).toMatchObject({ type: 'react', emoji: '👍', active: true });

  // Their menu says the same.
  press(tools().getByRole('button', { name: 'More actions' }));
  expect(screen.getByRole('menuitem', { name: most })).toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByRole('menuitemcheckbox', { name: 'Red heart. ' + most })).toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByRole('menuitemcheckbox', { name: 'Thumbs up' })).not.toHaveAttribute('aria-disabled');
});

it('has the quick reactions and the way to all others in the menu of the message', async () => {
  const { socket } = await openGroups(crew);
  socket.page([hello({ emoji: '❤️', by: [you] })]);
  act(() => article('Hello').focus());
  fireEvent.contextMenu(article('Hello'), { button: 0, clientX: 40, clientY: 20 });
  const row = within(screen.getByRole('group', { name: 'Reactions' }));
  expect(row.getAllByRole('menuitemcheckbox').map(item => [item.ariaLabel, item.ariaChecked])).toEqual([
    ['Thumbs up', 'false'], ['Red heart', 'true'], ['Face with tears of joy', 'false'],
  ]);
  press(row.getByRole('menuitem', { name: 'Add reaction' }));
  expect(screen.queryByRole('menu')).toBeNull();
  const search = panel().getByRole('searchbox', { name: 'Search emoji' });
  expect(search).toHaveFocus();
  fireEvent.change(search, { target: { value: 'fire' } });
  fireEvent.keyDown(search, { key: 'Enter' });
  expect(socket.request.command).toMatchObject({ type: 'react', emoji: '🔥', active: true });
  // Where the keyboard was before the menu.
  expect(article('Hello')).toHaveFocus();
});

it('changes nothing in an archive, and still says who reacted', async () => {
  const { socket } = await openAt('/friends', direct(mara, 'archived', { direct: { peer: mara, name: 'Mara', state: 'archived', endedAt: 1 } }));
  press(screen.getByRole('button', { name: /^Mara/ }));
  press(screen.getByRole('button', { name: 'Read messages' }));
  socket.page([message('m', { body: 'Hello', revision: undefined, emojiReactions: [{ emoji: '👍', by: [you, mara] }] })]);
  const list = within(here().getByRole('list', { name: 'Reactions' }));
  expect(list.getByRole('listitem')).toHaveTextContent('Thumbs up, 2: you and Mara');
  expect(list.queryByRole('button')).toBeNull();
  expect(here().queryByRole('button', { name: 'Add reaction' })).toBeNull();
});

describe('on a server that knows five reactions', () => {
  const old = (...reactions: NonNullable<ChannelMessage['reactions']>) => [message('m', { body: 'Hello', reactions })];

  it('offers those five, one for each person, and leaves out the other quick ones', async () => {
    saveAppSettings({ quickReactions: ['🚀', '❤️', '😮'] });
    const { socket } = await openGroups(crew);
    socket.page(old({ reaction: 'like', count: 3, mine: true }));
    expect(namesOf(tools().getAllByRole('button'))).toEqual(['Red heart', 'Face with open mouth', 'Add reaction', 'Reply', 'More actions']);
    expect(namesOf(chips())).toEqual(['Thumbs up, 3: you and 2 others']);
    press(tools().getByRole('button', { name: 'Add reaction' }));
    expect(panel().queryByRole('searchbox')).toBeNull();
    expect(panel().getAllByRole('button').map(item => [item.ariaLabel, item.ariaPressed])).toEqual([
      ['Thumbs up', 'true'], ['Red heart', 'false'], ['Face with tears of joy', 'false'], ['Party popper', 'false'], ['Face with open mouth', 'false'],
    ]);
    press(panel().getByRole('button', { name: 'Red heart' }));
    expect(socket.request.command).toEqual({ type: 'setReaction', groupId: 'g', channelId: 't', messageId: 'm', revision: 0, reaction: 'love', active: true });
    expect(namesOf(chips())).toEqual(['Thumbs up, 2', 'Red heart, 1: you']);
    socket.page(old({ reaction: 'love', count: 1, mine: true }, { reaction: 'like', count: 2, mine: false }));
    await settled();
    expect(namesOf(chips())).toEqual(['Thumbs up, 2', 'Red heart, 1: you']);
    expect(socket.commands.some(({ type }) => type === 'react')).toBe(false);
  });

  it('takes back what it refused, and says why', async () => {
    const { socket } = await openGroups(crew);
    socket.page(old({ reaction: 'like', count: 2, mine: true }));
    press(tools().getByRole('button', { name: 'Red heart' }));
    expect(namesOf(chips())).toEqual(['Thumbs up, 1', 'Red heart, 1: you']);
    expect(chip(/^Red heart/)).toHaveAttribute('data-pending');
    socket.refuse('unavailable');
    await settled();
    expect(namesOf(chips())).toEqual(['Thumbs up, 2: you and 1 other']);
    expect(here().getByRole('alert')).toHaveTextContent('Your reaction wasn’t saved. The server is busy. Try again in a moment.');
    press(here().getByRole('button', { name: 'Try again' }));
    expect(socket.request.command).toMatchObject({ type: 'setReaction', reaction: 'love', active: true });
    socket.refuse('conflict');
    await settled();
    expect(here().getByRole('alert')).toHaveTextContent('Your reaction wasn’t saved. This message changed in the meantime.');
    press(here().getByRole('button', { name: 'OK' }));
    expect(here().queryByRole('alert')).toBeNull();
  });
});
