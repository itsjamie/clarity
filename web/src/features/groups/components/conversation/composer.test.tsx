import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { article, openGroups, pick, settled } from '@/testing/app';
import { loadAppSettings } from '@/lib/settings/app-settings';
import { dan, group, GroupsSocket, mara, member, message, stubServer, you } from '@/testing/groups-server';
import { press } from '@/testing/press';
import type { MediaFacts } from '../../session/file-machine';
import { readVideo } from '../../session/read-video';

const crew = group({ members: [member(you, { role: 'owner' }), member(mara, { name: 'Mara' }), member(dan, { name: 'Dan' })] });
const button = (name: string) => screen.getByRole('button', { name });
const composer = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Message #general' });
const write = (value: string) => fireEvent.change(composer(), { target: { value } });
const reply = (body: string | RegExp) => press(within(screen.getByText(body, { selector: '.message__text' }).closest<HTMLElement>('[data-message]')!).getByRole('button', { name: 'Reply' }));
/** Finds an emoji in the open panel, by its whole name. */
const emoji = (name: string) => {
  const panel = within(screen.getByRole('dialog', { name: 'Emoji' }));
  fireEvent.change(panel.getByRole('searchbox', { name: 'Search emoji' }), { target: { value: name } });
  return panel.getByRole('button', { name });
};
const search = (words: string) => {
  press(button('Search messages'));
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search messages' }), { target: { value: words } });
  fireEvent.submit(screen.getByRole('search'));
};

vi.mock('../../session/read-video');

beforeEach(stubServer);

it('replies to a message that a search took off the screen', async () => {
  const { socket } = await openGroups(crew);
  const question = message('q', { body: 'Who asks @' + dan + '?' });
  socket.page([question]);
  reply(/Who asks/u);
  // Names, not codes.
  expect(screen.getByText(/^Replying to/u).textContent).toBe('Replying to Mara: Who asks @Dan?');
  expect(composer()).toHaveAccessibleDescription(/Replying to Mara.*Who asks @Dan\?/u);
  search('tent');
  socket.page([message('t', { body: 'The tent fits four' })]);
  write('Me');
  press(button('Send'));
  expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'Me', replyTo: { id: 'q', revision: 0 } });
});

it('does not retire a reply to a search result while cached history catches up', async () => {
  const { socket } = await openGroups(crew);
  socket.page([message('q', { body: 'Which day?' })]);
  search('tent');
  const changed = message('q', { body: 'Which tent?', revision: 1 });
  socket.page([changed]);
  press(within(screen.getByRole('article')).getByRole('button', { name: 'Reply' }));
  write('The green one');
  press(button('Close search'));
  socket.page([changed]);
  press(button('Send'));
  expect(socket.request.command).toMatchObject({ type: 'postMessage', replyTo: { id: 'q', revision: 1 } });
});

it('edits the last own message with Up in an empty box, and goes on writing after it', async () => {
  const { socket } = await openGroups(crew);
  const messages = [message('a', { author: you, body: 'First' }), message('b', { author: you, body: 'Ask @' + dan }), message('c', { body: 'I did' })];
  socket.page(messages);
  const editor = () => screen.queryByRole('textbox', { name: 'Edit message' });
  const up = (more = {}) => fireEvent.keyDown(composer(), { key: 'ArrowUp', ...more });
  // The cursor has somewhere to go, or someone selects.
  write('Two\nlines');
  up();
  write('');
  up({ shiftKey: true });
  expect(editor()).toBeNull();
  up();
  expect(editor()).toHaveFocus();
  expect(editor()).toHaveValue('Ask @Dan');
  fireEvent.keyDown(editor()!, { key: 'Escape' });
  expect(composer()).toHaveFocus();
  // Whoever comes from a message goes back to it.
  pick('Edit', within(article('First')).getByRole('button', { name: 'More actions' }));
  fireEvent.keyDown(editor()!, { key: 'Escape' });
  expect(article('First')).toHaveFocus();

  // An edit that was left open goes on, and waits for that after a search.
  up();
  fireEvent.change(editor()!, { target: { value: 'Ask @Dan again' } });
  search('did');
  socket.page([message('c', { body: 'I did' })]);
  expect(editor()).toBeNull();
  press(button('Close search'));
  expect(editor()).toHaveValue('Ask @Dan again');
  expect(editor()).not.toHaveFocus();
  // Back in the history, which catches up.
  socket.page(messages);
  composer().focus();
  up();
  expect(editor()).toHaveFocus();
  fireEvent.keyDown(editor()!, { key: 'Enter' });
  expect(socket.request.command).toMatchObject({ type: 'editMessage', messageId: 'b', body: 'Ask @' + dan + ' again' });
  socket.page([message('b', { author: you, body: 'Ask @' + dan + ' again', revision: 1 })]);
  await settled();
  expect(composer()).toHaveFocus();

  // One that is on its way is the last one, and cannot be edited yet.
  write('Wiat');
  press(button('Send'));
  up();
  expect(editor()).toBeNull();
});

it('leads back to an edit that is not on screen, and lets nobody type over it', async () => {
  const { socket } = await openGroups(crew);
  const mine = message('m', { author: you, body: 'Bring the tent', sentAt: 1_790_000_000 });
  const next = message('n', { author: you, body: 'And the stove', sentAt: 1_790_000_100 });
  socket.page([mine, next]);
  const editor = () => screen.queryByRole('textbox', { name: 'Edit message' });
  const hint = () => screen.queryByText('You’re still editing a message.');
  // Nothing is typed yet, so the editor moves on, and nobody misses it.
  pick('Edit', within(article('And the stove')).getByRole('button', { name: 'More actions' }));
  pick('Edit', within(article('Bring the tent')).getByRole('button', { name: 'More actions' }));
  expect(editor()).toHaveValue('Bring the tent');
  expect(editor()).toHaveFocus();
  search('stove');
  socket.page([next]);
  expect(hint()).toBeNull();
  press(button('Close search'));
  socket.page([mine, next]);
  fireEvent.change(editor()!, { target: { value: 'Bring both tents' } });
  press(within(article('And the stove')).getByRole('button', { name: 'More actions' }));
  expect(screen.getByRole('menuitem', { name: 'Delete' })).toBeVisible();
  expect(screen.queryByRole('menuitem', { name: 'Edit' })).toBeNull();
  fireEvent.keyDown(screen.getByRole('menu'), { key: 'Escape' });
  expect(hint()).toBeNull();

  // A search looks elsewhere.
  search('stove');
  socket.page([next]);
  expect(hint()).toBeVisible();
  press(button('Continue editing'));
  expect(editor()).toHaveFocus();
  expect(editor()).toHaveValue('Bring both tents');
  expect(hint()).toBeNull();

  // So much came that the history starts again from its end.
  const fall = (at: number) => {
    composer().focus();
    socket.push({ ...crew, channels: [{ ...crew.channels[0]!, unread: at }] });
    socket.page(Array.from({ length: 30 }, (_, index) => message('new' + (at + index), { body: 'New ' + index, sentAt: 1_790_001_000 + at + index })), { hasOlder: true });
    expect(editor()).toBeNull();
    press(button('Continue editing'));
    expect(socket.request.command).toMatchObject({ type: 'history', before: 'new' + at });
  };
  fall(30);
  socket.page([mine, next]);
  expect(editor()).toHaveFocus();
  expect(editor()).toHaveValue('Bring both tents');
  // Whoever gives that up goes on writing, also when the message comes after all.
  fall(60);
  press(button('Stop'));
  socket.page([mine, next]);
  expect(editor()).toHaveValue('Bring both tents');
  expect(composer()).toHaveFocus();
  fireEvent.keyDown(composer(), { key: 'ArrowUp' });
  expect(editor()).toHaveFocus();
  fireEvent.keyDown(editor()!, { key: 'Escape' });
  expect(composer()).toHaveFocus();
});

it('says when the message to answer changed or went, and sends nothing then', async () => {
  const { socket } = await openGroups(crew);
  socket.page([message('q', { body: 'Who drives?' }), message('r', { body: 'Anyone?', sentAt: 1_790_000_100 })]);
  reply('Who drives?');
  write('Me');
  socket.push(crew);
  const { commands } = socket;
  socket.push({ ...crew, channels: [{ ...crew.channels[0]!, unread: 1 }] });
  socket.page([message('r', { body: 'Anyone?', sentAt: 1_790_000_100 })]);
  expect(screen.getByText('The message you’re answering changed or is gone.')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Send' })).toBeNull();
  press(button('Cancel reply'));
  press(button('Send'));
  expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'Me' });
  expect(socket.request.command).not.toHaveProperty('replyTo');
  expect(commands.some(({ type }) => type === 'postMessage')).toBe(false);
});

it('keeps an attached video local when the message it would answer changes', async () => {
  const group = { ...crew, media: { size: 50 * 1024 * 1024 } };
  const { socket } = await openGroups(group);
  const question = message('q', { body: 'Which trail?' });
  socket.page([question]);
  reply('Which trail?');
  const file = new File(['film'], 'trip.mp4');
  vi.mocked(readVideo).mockResolvedValueOnce({ file, media: { kind: 'video', milliseconds: 2_000 } });
  fireEvent.change(screen.getByLabelText('Choose a file'), { target: { files: [file] } });
  await settled();
  expect(button('Send')).toBeVisible();

  socket.push({ ...group, channels: [{ ...group.channels[0]!, unread: 1 }] });
  socket.page([{ ...question, body: 'Which day?', revision: 1 }]);
  expect(screen.getByRole('alert')).toHaveTextContent('Cancel the reply to send.');
  expect(composer()).toHaveAccessibleDescription(/Cancel the reply to send\./u);
  expect(screen.queryByRole('button', { name: 'Send' })).toBeNull();
  fireEvent.keyDown(composer(), { key: 'Enter' });
  expect(button('Remove file')).toBeVisible();
  press(button('Cancel reply'));
  expect(button('Send')).toBeVisible();
  expect(screen.getByText('trip.mp4')).toBeVisible();
  expect(composer()).not.toHaveAccessibleDescription(/Cancel the reply/u);
});

it('keeps a file local when a search hides a reply already known to be stale', async () => {
  const { socket } = await openGroups(crew);
  const question = message('q', { body: 'Which trail?' });
  socket.page([question]);
  reply('Which trail?');
  const file = new File(['trail'], 'map.txt');
  fireEvent.change(screen.getByLabelText('Choose a file'), { target: { files: [file] } });
  socket.push({ ...crew, channels: [{ ...crew.channels[0]!, unread: 1 }] });
  socket.page([{ ...question, body: 'Which day?', revision: 1 }]);
  expect(screen.queryByRole('button', { name: 'Send' })).toBeNull();

  search('tent');
  socket.page([message('t', { body: 'The tent fits four' })]);
  expect(screen.queryByRole('button', { name: 'Send' })).toBeNull();
  expect(composer()).toHaveAccessibleDescription(/Cancel the reply to send/u);
  press(button('Cancel reply'));
  expect(screen.getByText('map.txt')).toBeVisible();
  expect(button('Send')).toBeVisible();
});

it('marks a draft that cannot be sent and explains the keys for the active choice', async () => {
  const { socket } = await openGroups(crew);
  socket.page([]);
  write('Pack @Ma');
  expect(screen.getByText(/Enter to choose/u)).toBeInTheDocument();
  fireEvent.keyDown(composer(), { key: 'Escape' });
  expect(screen.getByText(/Shift\+Enter for a new line/u)).toBeInTheDocument();
  write('x'.repeat(3073));
  expect(composer()).toBeInvalid();
  expect(screen.queryByText(/Enter to send/u)).toBeNull();
  write('Fixed');
  expect(composer()).toBeValid();
});

it('drops a reply with Esc, and goes on in the message box after it drops something', async () => {
  const { socket } = await openGroups(crew);
  socket.page([message('q', { body: 'Who drives?' })]);
  reply('Who drives?');
  write('Me');
  expect(fireEvent.keyDown(composer(), { key: 'Escape' })).toBe(true);
  expect(screen.queryByText(/^Replying to/u)).toBeNull();
  expect(composer()).toHaveValue('Me');
  reply('Who drives?');
  button('Cancel reply').focus();
  press(button('Cancel reply'));
  expect(composer()).toHaveFocus();
  fireEvent.change(screen.getByLabelText('Choose a file'), { target: { files: [new File(['tent'], 'plans.txt')] } });
  button('Remove file').focus();
  press(button('Remove file'));
  expect(composer()).toHaveFocus();
});

it('shows names, and sends the friend codes behind them', async () => {
  const { socket } = await openGroups(crew);
  const mine = message('m', { author: you, body: '@' + dan + ' drives' });
  socket.page([mine]);
  fireEvent.change(composer(), { target: { value: 'Ask @m', selectionStart: 6, selectionEnd: 6 } });
  fireEvent.keyDown(composer(), { key: 'Enter' });
  expect(composer()).toHaveValue('Ask @Mara ');
  write('Ask @Mara or @dan');
  press(button('Send'));
  expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'Ask @' + mara + ' or @' + dan });
  socket.refuse('notFound');
  await settled();
  expect(composer()).toHaveValue('Ask @Mara or @dan');
  socket.page([mine]);

  press(within(screen.getByText(/drives/u, { selector: '.message__text' }).closest<HTMLElement>('[data-message]')!).getByRole('button', { name: 'More actions' }));
  press(screen.getByRole('menuitem', { name: 'Edit' }));
  const editor = screen.getByRole('textbox', { name: 'Edit message' });
  expect(editor).toHaveValue('@Dan drives');
  fireEvent.change(editor, { target: { value: '@Dan drives, and @Mara sings' } });
  fireEvent.keyDown(editor, { key: 'Enter' });
  expect(socket.request.command).toMatchObject({ type: 'editMessage', body: '@' + dan + ' drives, and @' + mara + ' sings' });
});

it('says in short why a message did not go out, and then goes on in the message box', async () => {
  const { socket } = await openGroups(crew);
  socket.page([]);
  write('Before the cut');
  press(button('Send'));
  act(() => socket.close());
  await settled();
  write('While offline');
  press(button('Send'));
  await settled();
  expect(screen.getAllByRole('alert').map(alert => alert.textContent)).toEqual([
    'Not sent. The connection was lost. Trying again soon won’t post it twice.', 'Not sent. You were offline.',
  ]);
  press(screen.getAllByRole('button', { name: 'Discard' })[0]!);
  expect(screen.queryByText('Before the cut')).toBeNull();
  expect(screen.getByText('While offline')).toBeVisible();
  expect(composer()).toHaveFocus();
});

it('goes on in the message box after someone deleted a message', async () => {
  const { socket } = await openGroups(crew);
  socket.page([message('m', { author: you, body: 'Oops' })]);
  const more = within(article('Oops')).getByRole('button', { name: 'More actions' });
  more.focus();
  pick('Delete', more);
  press(button('Delete message'));
  expect(composer()).not.toHaveFocus();
  socket.page([]);
  await waitFor(() => expect(composer()).toHaveFocus());
  expect(screen.queryByText('Oops')).toBeNull();
});

it('puts an emoji where the cursor is', async () => {
  const { socket } = await openGroups(crew);
  socket.page([]);
  write('Yes! See you');
  composer().setSelectionRange(4, 4);
  press(button('Add an emoji'));
  press(emoji('Party popper'));
  expect(composer()).toHaveValue('Yes!\u{1f389} See you');
  expect(composer()).toHaveFocus();
  expect(screen.queryByRole('dialog')).toBeNull();
  press(button('Send'));
  expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'Yes!\u{1f389} See you' });
});

it('puts in several emoji while Shift is held, and goes on behind them', async () => {
  const { socket } = await openGroups(crew);
  socket.page([]);
  write('Go !');
  composer().setSelectionRange(3, 3);
  press(button('Add an emoji'));
  fireEvent.click(emoji('Rocket'), { shiftKey: true });
  const search = screen.getByRole('searchbox', { name: 'Search emoji' });
  expect(search).toHaveFocus();
  fireEvent.change(search, { target: { value: 'fire' } });
  fireEvent.keyDown(search, { key: 'Enter', shiftKey: true });
  expect(composer()).toHaveValue('Go \u{1f680}\u{1f525}!');
  expect(search).toHaveFocus();
  fireEvent.keyDown(search, { key: 'Escape' });
  fireEvent.keyDown(search, { key: 'Escape' });
  expect(composer()).toHaveFocus();
  expect(composer().selectionStart).toBe('Go \u{1f680}\u{1f525}'.length);
});

it('sends what the box shows after someone takes an emoji away again', async () => {
  const { socket } = await openGroups(crew);
  socket.page([]);
  write('Hi');
  press(button('Add an emoji'));
  press(emoji('Party popper'));
  expect(composer()).toHaveValue('Hi\u{1f389}');
  write('Hi');
  press(button('Send'));
  expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'Hi' });
});

it('puts a person in front of what is there already, and goes on behind the space', async () => {
  const { socket } = await openGroups(crew);
  socket.page([]);
  const type = (value: string, cursor: number) => {
    composer().focus();
    write(value);
    composer().setSelectionRange(cursor, cursor);
    fireEvent.select(composer());
  };
  type('Ask @ma about it', 7);
  fireEvent.keyDown(composer(), { key: 'Enter' });
  expect(composer()).toHaveValue('Ask @Mara about it');
  expect(composer().selectionStart).toBe('Ask @Mara '.length);
  expect(screen.queryByRole('listbox')).toBeNull();
  type('Please ask @ma\nToday', 14);
  fireEvent.keyDown(composer(), { key: 'Enter' });
  expect(composer()).toHaveValue('Please ask @Mara \nToday');
  expect(screen.queryByRole('listbox')).toBeNull();
  press(button('Send'));
  expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'Please ask @' + mara + ' \nToday' });
});

describe('a word after a colon', () => {
  const list = () => screen.queryByRole('listbox', { name: 'Emoji' });
  const type = (value: string, cursor = value.length) => fireEvent.change(composer(), { target: { value, selectionStart: cursor, selectionEnd: cursor } });
  const key = (name: string) => fireEvent.keyDown(composer(), { key: name });
  const selected = () => within(list()!).getByRole('option', { selected: true });
  const start = async () => {
    localStorage.clear();
    const { socket } = await openGroups(crew);
    socket.page([]);
    act(() => composer().focus());
    return socket;
  };

  it('offers emoji the way @ offers people', async () => {
    const socket = await start();
    type('Fun :p');
    expect(list()).toBeNull();
    type('Fun :pa');
    expect(within(list()!).getAllByRole('option')).toHaveLength(8);
    expect(composer()).toHaveAttribute('aria-activedescendant', selected().id);
    type('Fun :party');
    // The one that a second colon would take comes first.
    expect(selected()).toHaveTextContent('🎈 Balloon');
    key('ArrowDown');
    expect(selected()).toHaveTextContent('🎂 Birthday cake');
    key('Enter');
    expect(composer()).toHaveValue('Fun 🎂 ');
    expect(list()).toBeNull();
    expect(composer()).toHaveFocus();
    expect(loadAppSettings().recentEmoji).toEqual(['🎂']);
    press(button('Send'));
    expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'Fun 🎂 ' });
  });

  it('keeps the chosen one on screen where there is no room for all', async () => {
    await start();
    const shown: Element[] = [];
    Element.prototype.scrollIntoView = function (this: Element) { shown.push(this); };
    onTestFinished(() => { Reflect.deleteProperty(Element.prototype, 'scrollIntoView'); });
    type('Fun :pa');
    key('ArrowUp');
    expect(selected()).toBe(within(list()!).getAllByRole('option').at(-1));
    expect(shown.at(-1)).toBe(selected());
    // Another word begins at the top again.
    type('Fun :party');
    expect(shown.at(-1)).toBe(within(list()!).getAllByRole('option')[0]);
  });

  it('puts one in with Tab or a press, in the middle of a text too', async () => {
    await start();
    type('A :rock for you', 7);
    key('Tab');
    expect(composer()).toHaveValue('A 🪨 for you');
    expect(composer().selectionStart).toBe('A 🪨 '.length);
    type(':fire');
    fireEvent.click(within(list()!).getByRole('option', { name: 'Fire' }));
    expect(composer()).toHaveValue('🔥 ');
    expect(composer()).toHaveFocus();
  });

  it('goes away with Esc or without a result, and then Enter sends what is there', async () => {
    const socket = await start();
    type('Ratio :ab');
    key('Escape');
    expect(list()).toBeNull();
    type('Ratio :abc');
    expect(list()).toBeNull();
    type('So :qqqq');
    expect(list()).toBeNull();
    key('Enter');
    expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'So :qqqq' });
  });

  it('becomes the emoji with a second colon', async () => {
    await start();
    type('Ha :joy');
    expect(selected()).toHaveTextContent('😂 Face with tears of joy');
    type('Ha :joy:');
    expect(composer()).toHaveValue('Ha 😂');
    expect(composer().selectionStart).toBe('Ha 😂'.length);
    expect(loadAppSettings().recentEmoji).toEqual(['😂']);
    // Also one whose name has spaces, and in front of other words.
    type(':red_heart you', 10);
    type(':red_heart: you', 11);
    expect(composer()).toHaveValue('❤️ you');
  });

  it.each([
    ['a word that is no emoji', ':qqqq', ':qqqq:'], ['a part of a word', ':jo', ':jo:'], ['a time', '10:30', '10:30:'], ['an address', 'http', 'http:'],
    ['two colons', ':', '::'], ['a text from the clipboard', '', 'ok :joy:'],
  ])('stays as it is for %s', async (_, before, after) => {
    await start();
    type(before);
    type(after);
    expect(composer()).toHaveValue(after);
    expect(list()).toBeNull();
  });
});

it('takes a file that someone drops on the conversation, and the first of several', async () => {
  const { socket } = await openGroups(crew);
  socket.page([message('m', { body: 'Old history' })]);
  const files = [new File(['tent, stove'], 'packing list.txt'), new File(['north'], 'route.txt')];
  const dataTransfer = { types: ['Files'], items: files.slice(0, 1), files, dropEffect: 'none' };
  const list = article('Old history');
  fireEvent.dragEnter(list, { dataTransfer });
  expect(screen.getByText('Drop a file to attach it')).toBeVisible();
  // Text that someone drags is none of its business.
  fireEvent.dragLeave(list, { relatedTarget: null });
  fireEvent.dragOver(list, { dataTransfer: { types: ['text/plain'] } });
  expect(screen.queryByText('Drop a file to attach it')).toBeNull();
  fireEvent.dragOver(list, { dataTransfer: { ...dataTransfer, items: files } });
  expect(screen.getByText('A message takes one file. Drop to attach the first.')).toBeVisible();
  fireEvent.drop(list, { dataTransfer });
  expect(screen.queryByText(/^A message takes one file/)).toBeNull();
  expect(screen.getByText('packing list.txt')).toBeVisible();
  expect(screen.queryByText('route.txt')).toBeNull();
  expect(composer()).toHaveFocus();
});

it('gets a video ready before it can go, and says when it cannot be read', async () => {
  let know!: (video?: { file: File; media: MediaFacts }) => void;
  vi.mocked(readVideo).mockImplementation(() => new Promise(resolve => { know = resolve; }));
  const { socket } = await openGroups({ ...crew, media: { size: 50 * 1024 * 1024 } });
  socket.page([message('m', { body: 'Old history' })]);
  const picker = screen.getByLabelText('Choose a file');
  expect(picker).toHaveAttribute('accept', expect.stringContaining('video/quicktime'));
  const file = new File(['film'], 'trip.mp4');
  fireEvent.change(picker, { target: { files: [file] } });
  expect(screen.getByText('Getting it ready…')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Send' })).toBeNull();
  know({ file, media: { kind: 'video', milliseconds: 65_000 } });
  expect(await screen.findByText('1:05, 1 KB')).toBeVisible();
  expect(button('Send')).toBeVisible();
  fireEvent.paste(composer(), { clipboardData: { files: [file], getData: () => '' } });
  expect(screen.getByText('Getting it ready…')).toBeVisible();
  know();
  expect(await screen.findByRole('alert')).toHaveTextContent('This video can’t be read. Choose another one.');
  expect(composer()).toHaveFocus();
});

it('keeps a pasted screenshot beside the draft until the user sends or removes it', async () => {
  const { socket } = await openGroups(crew);
  socket.page([]);
  write('Our route');
  const file = new File(['pixels'], 'blob', { type: 'image/png' });
  const items = [{ kind: 'string', type: 'text/html' }, { kind: 'file', type: file.type, getAsFile: () => file }];
  const clipboardData = { items, getData: () => '<img src="https://example.com/route">' };
  expect(fireEvent.paste(composer(), { clipboardData })).toBe(false);
  expect(screen.getByText('Pasted image.png')).toBeVisible();
  expect(composer()).toHaveValue('Our route');
  expect(composer()).toHaveFocus();
  expect(screen.queryByText('Uploading…')).toBeNull();
  press(button('Remove file'));
  expect(screen.queryByText('Pasted image.png')).toBeNull();
  expect(composer()).toHaveValue('Our route');
  write('');
  const files = [new File(['photo'], '', { type: 'image/jpeg' })];
  expect(fireEvent.paste(composer(), { clipboardData: { files, getData: () => '' } })).toBe(false);
  expect(screen.getByText('Pasted image.jpg')).toBeVisible();
  press(button('Send'));
  expect(screen.getByText('Uploading…')).toBeVisible();
  press(button('Cancel upload'));
});

it('keeps a copied screenshot name safe for sharing and leaves plain text pastes alone', async () => {
  const { socket } = await openGroups(crew);
  socket.page([]);
  const text = { files: [], items: [{ kind: 'string', type: 'text/plain' }], getData: () => 'a note' };
  expect(fireEvent.paste(composer(), { clipboardData: text })).toBe(true);
  expect(screen.queryByRole('button', { name: 'Remove file' })).toBeNull();
  const files = [new File(['pixels'], 'Screenshot at 10.20.30.png', { type: 'image/png' })];
  expect(fireEvent.paste(composer(), { clipboardData: { files, getData: () => '' } })).toBe(false);
  expect(screen.getByText('Screenshot at 10-20-30.png')).toBeVisible();
});

it('pastes the words that Word or Excel copied, and not the picture of them beside', async () => {
  const { socket } = await openGroups(crew);
  socket.page([message('m', { body: 'Old history' })]);
  const files = [new File(['tent'], 'plans.txt')];
  // The browser puts the text in, as long as nobody stops it.
  const paste = (text: string, markup = '') => fireEvent.paste(composer(), { clipboardData: { files, getData: (type: string) => type === 'text/html' ? markup : text } });
  expect(paste('Tent\t2', '<style>td { color: red }</style><table><tr><td>Tent</td><td>2</td></tr></table>')).toBe(true);
  expect(screen.queryByText('plans.txt')).toBeNull();
  // A picture from a page brings its address, and a file on a Mac its name.
  expect(paste('https://example.com/tent.png', '<img src="https://example.com/tent.png" alt="Our tent">')).toBe(false);
  expect(screen.getByText('plans.txt')).toBeVisible();
  expect(paste('plans.txt')).toBe(false);
});

it('says who can open a file before it goes, and lets the message with it say that it arrived', async () => {
  const { socket } = await openGroups(crew);
  socket.page([message('m', { body: 'Old history' })]);
  const caption = 'Visible to everyone in Weekend crew, now and later';
  expect(composer()).toHaveAccessibleDescription(caption);
  fireEvent.change(screen.getByLabelText('Choose a file'), { target: { files: [new File(['tent'], 'plans.txt')] } });
  expect(composer()).toHaveAccessibleDescription('Everyone in Weekend crew, now and later, and whoever runs the server, can open the file for 7 days.');
  press(button('Send'));
  await waitFor(() => expect(GroupsSocket.all).not.toHaveLength(0));
  expect(screen.getByText('Uploading…')).toBeVisible();
  press(button('Cancel upload'));
  await settled();
  expect(composer()).toHaveAccessibleDescription(caption);
});
