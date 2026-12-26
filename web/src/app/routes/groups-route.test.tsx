import { act, fireEvent, screen, within } from '@testing-library/react';
import { article, openGroups, pick, settled } from '@/testing/app';
import { dan, direct, group, mara, member, message, stubServer, text, you } from '@/testing/groups-server';
import { setMedia, TOUCH } from '@/testing/media';
import { press } from '@/testing/press';

const target = { groupId: 'g', channelId: 't' };
const history = { type: 'history', ...target };
const button = (name: string | RegExp) => screen.getByRole('button', { name });
const composer = (name = '#general') => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Message ' + name });
const write = (value: string, name?: string) => fireEvent.change(composer(name), { target: { value } });
const send = () => press(button('Send'));
const tools = (body: string) => within(within(article(body)).getByRole('group', { name: 'Message actions' }));
const more = (body: string) => tools(body).getByRole('button', { name: 'More actions' });
const editor = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Edit message' });
const crew = [member(you, { role: 'owner' }), member(mara, { name: 'Mara' })];
/** The same group with something new in it, which makes the app read again. */
const news = (unread: number) => group({ members: crew, channels: [text('t', 'general', { unread })] });

beforeEach(stubServer);
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('Reading', () => {
  it('keeps the page, an open edit and the draft when a poll finds the server busy', async () => {
    const { socket } = await openGroups(news(0));
    expect(socket.request).toEqual({ requestId: 2, command: history });
    socket.page([message('m', { author: you, body: 'Old history' })]);
    write('Unsent');
    pick('Edit', more('Old history'));
    fireEvent.change(editor(), { target: { value: 'half done' } });
    socket.push(news(1));
    expect(socket.request.command).toEqual(history);
    socket.refuse('rateLimited');
    expect(editor()).toHaveValue('half done');
    expect(composer()).toHaveValue('Unsent');
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('says why earlier messages are missing, and tries again without losing the draft', async () => {
    const { socket } = await openGroups(news(0));
    socket.page([message('m', { body: 'Old history' })], { hasOlder: true });
    write('Unsent');
    const older = button('Earlier messages');
    press(older);
    expect(socket.request.command).toEqual({ ...history, before: 'm' });
    // It is one button all the time, so the keyboard gets past it.
    expect(older).toHaveAttribute('aria-busy', 'true');
    expect(older).toHaveFocus();
    // It says so itself, and the header does not say it again.
    expect(screen.queryByText('Loading')).toBeNull();
    socket.refuse('rateLimited');
    expect(screen.getByText('Old history')).toBeVisible();
    expect(screen.getByRole('alert')).toHaveTextContent(/Earlier messages didn’t load\. Too many requests/);
    write('Still typing');
    expect(button('Try again')).toBe(older);
    press(older);
    expect(socket.request.command).toEqual({ ...history, before: 'm' });
    expect(older).toHaveFocus();
    socket.page([message('l', { body: 'Older history' })]);
    expect(screen.getByText('Older history')).toBeVisible();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(composer()).toHaveValue('Still typing');
  });

  it('offers to try again when nothing could be read', async () => {
    const { socket } = await openGroups(news(0));
    socket.refuse('unavailable');
    expect(screen.getByRole('alert')).toHaveTextContent(/The messages didn’t load.*The server is busy/);
    press(button('Try again'));
    expect(socket.request).toEqual({ requestId: 3, command: history });
    socket.page([message('m', { body: 'There it is' })]);
    expect(screen.getByText('There it is')).toBeVisible();
  });

  it('never shows a late page after someone was blocked, and starts again without the draft', async () => {
    const { socket } = await openGroups(news(0));
    socket.page([message('m', { body: 'From Mara' })]);
    write('Private draft');
    socket.push(news(1));
    const { requestId } = socket.request;
    socket.push(group({ members: [crew[0]!, member(mara, { blocked: true })] }));
    expect(screen.queryByText('From Mara')).toBeNull();
    expect(composer()).toHaveValue('');
    socket.page([message('s', { body: 'Stale message' })]);
    expect(screen.queryByText('Stale message')).toBeNull();
    expect(socket.request).toEqual({ requestId: requestId + 1, command: history });
    socket.page([]);
    expect(screen.getByRole('heading', { name: 'This is the start of #general.' })).toBeVisible();
    expect(composer()).toHaveValue('');
  });

  it('keeps the draft when someone who was blocked before leaves the group', async () => {
    const blocked = member(mara, { blocked: true });
    const { socket } = await openGroups(group({ members: [crew[0]!, blocked, member(dan)] }));
    socket.page([message('m', { author: dan, body: 'Hello' })]);
    write('Still typing');
    const field = composer();
    socket.push(group({ members: [crew[0]!, member(dan)] }));
    expect(screen.getByText('Hello')).toBeVisible();
    expect(composer()).toBe(field);
    expect(field).toHaveValue('Still typing');
  });

  it('searches, reads earlier results, and goes back to the latest messages', async () => {
    const { socket } = await openGroups(news(0));
    socket.page([message('m', { body: '<hello>' })]);
    write('Draft');
    press(button('Search messages'));
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search messages' }), { target: { value: ' hello\t' } });
    fireEvent.submit(screen.getByRole('search'));
    const search = { type: 'searchMessages', ...target, query: 'hello' };
    expect(socket.request.command).toEqual(search);
    socket.page([message('m', { body: '<hello>' })], { hasOlder: true });
    // Nobody's text becomes markup. What was searched for stands out.
    expect(screen.getAllByRole('article')).toHaveLength(1);
    const words = screen.getByText('hello', { selector: 'mark' }).parentElement!;
    expect(words).toHaveTextContent(/^<hello>$/);
    expect(words.querySelector('hello')).toBeNull();
    // The way to its place in the conversation takes the room of the quick reactions.
    const tools = within(screen.getByRole('group', { name: 'Message actions' }));
    expect(tools.getAllByRole('button').map(item => item.getAttribute('aria-label') ?? item.textContent)).toEqual(['Show in conversation', 'Add reaction', 'Reply', 'More actions']);
    press(button('Earlier results'));
    expect(socket.request.command).toEqual({ ...search, before: 'm' });
    socket.page([message('l', { body: 'Hello there' })]);
    expect(screen.getAllByRole('article').map(item => item.querySelector('.message__text')!.textContent)).toEqual(['Hello there', '<hello>']);
    expect(screen.queryByRole('button', { name: 'Earlier results' })).toBeNull();
    press(button('Close search'));
    // The conversation is back at once, and catches up.
    expect(screen.queryByText('Hello there')).toBeNull();
    expect(screen.getByText('<hello>')).toBeVisible();
    expect(socket.request.command).toEqual(history);
    socket.page([message('m', { body: '<hello>' })]);
    expect(screen.getAllByRole('list', { name: 'Messages' })).toHaveLength(1);
    expect(composer()).toHaveValue('Draft');
  });

  it('says when a search finds nothing, and closes it once someone writes something', async () => {
    const { socket } = await openGroups(news(0));
    socket.page([message('m', { body: 'Old history' })]);
    press(button('Search messages'));
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search messages' }), { target: { value: 'boat' } });
    fireEvent.submit(screen.getByRole('search'));
    socket.page([]);
    expect(screen.getByRole('heading', { name: 'No messages match' })).toBeVisible();
    write('Who has the boat?');
    press(button('Send'));
    const { nonce } = socket.request.command as { nonce: string };
    socket.page([message('m', { body: 'Old history' }), message('n', { author: you, body: 'Who has the boat?' })], { ack: nonce });
    await settled();
    expect(screen.getByText('Old history')).toBeVisible();
    expect(screen.queryByRole('search')).toBeNull();
  });

  it('reads out what others write, and drops it once they change or delete it', async () => {
    const { socket } = await openGroups(news(0));
    // The first one belongs to the history, the other one to the message box.
    const said = () => within(screen.getByRole('region', { name: 'Messages in general' })).getAllByRole('status')[0]!.textContent;
    const old = message('1', { body: 'Old history' });
    const page = (...messages: ReturnType<typeof message>[]) => {
      socket.push(news(1));
      socket.page([old, ...messages]);
    };
    socket.page([old]);
    expect(said()).toBe('');
    const mine = message('3', { author: you, body: 'Mine' });
    page(message('2', { body: 'Secret' }), mine);
    expect(said()).toBe('Mara: Secret');
    page(message('2', { body: 'Better', revision: 1 }), mine);
    expect(said()).toBe('');
    page(mine, message('4', { body: 'Another' }));
    expect(said()).toBe('Mara: Another');
    page(mine);
    expect(said()).toBe('');
  });

  it('marks as read only when asked while the window is in the background, and keeps the draft', async () => {
    const unread = message('m', { body: 'hello', unread: true });
    const { socket } = await openGroups(news(100));
    expect(within(screen.getByRole('navigation', { name: 'Weekend crew' })).getByText('99+')).toBeInTheDocument();
    socket.page([message('r', { body: 'read before' }), unread], { hasOlder: true });
    expect(screen.getByRole('separator', { name: 'New messages' })).toBeInTheDocument();
    write('Draft');
    vi.spyOn(document, 'hasFocus').mockReturnValue(false);
    fireEvent.scroll(window);
    expect(socket.request.command).toEqual(history);
    pick('Mark as read', within(screen.getByRole('region', { name: 'Messages in general' })).getByRole('button', { name: 'More' }));
    expect(socket.request.command).toEqual({ type: 'markRead', ...target, through: 'm' });
    socket.page([{ ...unread, unread: false }]);
    expect(screen.queryByRole('separator', { name: 'New messages' })).toBeNull();
    expect(composer()).toHaveValue('Draft');
  });

  it('says when messages could not be marked as read, and tries again', async () => {
    const unread = message('m', { body: 'hello', unread: true });
    const { socket } = await openGroups(news(100));
    socket.page([message('r', { body: 'read before' }), unread], { hasOlder: true });
    vi.spyOn(document, 'hasFocus').mockReturnValue(false);
    const mark = { type: 'markRead', ...target, through: 'm' };
    pick('Mark as read', within(screen.getByRole('region', { name: 'Messages in general' })).getByRole('button', { name: 'More' }));
    socket.refuse('unavailable');
    await settled();
    expect(screen.getByText('Not marked as read. The server is busy. Try again in a moment.')).toBeVisible();
    press(button('Try again'));
    expect(socket.request.command).toEqual(mark);
    socket.page([{ ...unread, unread: false }]);
    await settled();
    expect(screen.queryByText(/Not marked as read/)).toBeNull();
    expect(screen.queryByRole('separator', { name: 'New messages' })).toBeNull();
  });
});

describe('Writing', () => {
  it('keeps the focus through a poll, and sends what was asked meanwhile right after it', async () => {
    const { socket } = await openGroups(news(0));
    const old = message('m', { author: you, body: 'Old history' });
    socket.page([old]);
    const reply = tools('Old history').getByRole('button', { name: 'Reply' });
    act(() => reply.focus());
    socket.push(news(1));
    expect(socket.request.command).toEqual(history);
    expect(reply).toHaveFocus();
    write('Quick');
    send();
    // It shows at once, and the composer is free for the next one.
    expect(screen.getByText('Quick')).toBeVisible();
    expect(screen.getByText('Sending…')).toBeVisible();
    expect(composer()).toHaveValue('');
    expect(composer()).toHaveFocus();
    expect(socket.request.command).toEqual(history);
    socket.page([old]);
    expect(socket.request.command).toMatchObject({ type: 'postMessage', ...target, body: 'Quick' });
    const { nonce } = socket.request.command as { nonce: string };
    socket.page([old, message('q', { author: you, body: 'Quick' })], { ack: nonce });
    await settled();
    expect(screen.queryByText('Sending…')).toBeNull();
    expect(screen.getAllByText('Quick')).toHaveLength(1);

    // An edit that waited and was refused still has its text.
    pick('Edit', more('Old history'));
    fireEvent.change(editor(), { target: { value: 'better' } });
    socket.push(news(2));
    press(button('Save'));
    expect(editor()).toHaveAttribute('readonly');
    expect(socket.request.command).toEqual(history);
    socket.page([old]);
    expect(socket.request.command).toMatchObject({ type: 'editMessage', messageId: 'm', body: 'better' });
    socket.refuse('rateLimited');
    await settled();
    expect(editor()).toHaveValue('better');
    expect(editor()).not.toHaveAttribute('readonly');
    expect(screen.getByRole('alert')).toHaveTextContent(/Not saved\. Too many requests/);
  });

  it('puts a refused message back in front of what was typed since, with the reason', async () => {
    const { socket } = await openGroups(news(0));
    socket.page([]);
    write('hello');
    send();
    write('more');
    socket.refuse('conflict');
    await settled();
    expect(composer()).toHaveValue('hello\nmore');
    expect(screen.getByRole('alert')).toHaveTextContent(/Not sent\. Something changed/);
    // Reading again does not take the text away.
    socket.push(news(1));
    socket.page([]);
    expect(composer()).toHaveValue('hello\nmore');
    write('hello');
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('keeps a message that may have arrived, and sends it again as the same one', async () => {
    const { socket } = await openGroups(news(0));
    socket.page([]);
    const field = composer();
    write('hello');
    send();
    const { nonce } = socket.request.command as { nonce: string };
    write('follow-up');
    socket.refuse('rateLimited');
    await settled();
    expect(screen.getByText('hello')).toBeVisible();
    expect(screen.getByRole('alert')).toHaveTextContent(/Not sent\. Too many requests/);
    expect(composer()).toBe(field);
    expect(field).toHaveValue('follow-up');
    press(button('Try again'));
    expect(socket.request.command).toEqual({ type: 'postMessage', ...target, body: 'hello', nonce });
    expect(field).toHaveFocus();
    socket.page([message('h', { author: you, body: 'hello' })], { ack: nonce });
    await settled();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(field).toHaveValue('follow-up');
  });

  it('edits and deletes only the revision on screen, and leaves the composer alone', async () => {
    const own = message('m', { author: you, body: 'before' });
    const others = [message('o', { body: 'Not mine' }), message('l', { author: you, body: 'From an old server', revision: undefined })];
    const { socket } = await openGroups(news(0));
    socket.page([...others, own]);
    press(more('Not mine'));
    expect(screen.queryByRole('menuitem', { name: 'Edit' })).toBeNull();
    expect(screen.queryByRole('menuitem', { name: 'Delete' })).toBeNull();
    press(more('Not mine'));
    press(more('From an old server'));
    expect(screen.getAllByRole('menuitem').map(item => item.textContent)).toEqual(['Copy text']);
    press(more('From an old server'));

    write('Draft');
    pick('Edit', more('before'));
    fireEvent.change(editor(), { target: { value: 'after' } });
    press(button('Save'));
    expect(socket.request.command).toEqual({ type: 'editMessage', ...target, messageId: 'm', revision: 0, body: 'after' });
    expect(composer()).toBeEnabled();
    const changed = [...others, { ...own, body: 'after', revision: 1 }];
    socket.page(changed);
    await settled();
    expect(screen.getByText('(edited)')).toBeVisible();
    expect(composer()).toHaveValue('Draft');

    // Sending empties the composer in place. An open editor is not part of it.
    pick('Edit', more('after'));
    fireEvent.change(editor(), { target: { value: 'half done' } });
    const open = editor();
    send();
    const { nonce } = socket.request.command as { nonce: string };
    socket.page([...changed, message('d', { author: you, body: 'Draft' })], { ack: nonce });
    await settled();
    expect(composer()).toHaveValue('');
    expect(editor()).toBe(open);
    expect(open).toHaveValue('half done');

    // New posts can push the message off the page while its edit is open.
    socket.push(news(1));
    socket.page(others);
    expect(screen.queryByRole('textbox', { name: 'Edit message' })).toBeNull();
    expect(screen.getByRole('textbox', { name: 'Unsaved edit' })).toHaveValue('half done');
    press(button('Discard'));
    expect(screen.queryByRole('textbox', { name: 'Unsaved edit' })).toBeNull();
    expect(composer()).toHaveFocus();

    socket.push(news(2));
    socket.page(changed);
    const before = socket.sent.length;
    pick('Delete', more('after'));
    press(button('Cancel'));
    expect(socket.sent).toHaveLength(before);
    pick('Delete', more('after'));
    press(button('Delete message'));
    expect(socket.request.command).toEqual({ type: 'deleteMessage', ...target, messageId: 'm', revision: 1 });
    write('Next draft');
    socket.page(others);
    await settled();
    expect(screen.queryByText('after')).toBeNull();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(composer()).toHaveValue('Next draft');
  });

  it('sends with Return where there are keys, and only with the button on a touch screen', async () => {
    const { socket } = await openGroups(news(0));
    socket.page([]);
    const before = socket.sent.length;
    write('First line');
    // Three ways a browser says that Return belongs to the input method.
    fireEvent.keyDown(composer(), { key: 'Enter', isComposing: true });
    fireEvent.keyDown(composer(), { key: 'Enter', keyCode: 229 });
    fireEvent.keyDown(composer(), { key: 'Enter', shiftKey: true });
    act(() => setMedia(TOUCH));
    fireEvent.keyDown(composer(), { key: 'Enter' });
    expect(socket.sent).toHaveLength(before);
    expect(composer()).toHaveValue('First line');
    send();
    expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'First line' });
    socket.page([], { ack: (socket.request.command as { nonce: string }).nonce });
    act(() => setMedia());
    write('Second line');
    fireEvent.keyDown(composer(), { key: 'Enter' });
    expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'Second line' });
  });

  it('saves an edit with Return, but not in the middle of composing or on a touch screen', async () => {
    const { socket } = await openGroups(news(0));
    socket.page([message('m', { author: you, body: 'before' })]);
    pick('Edit', more('before'));
    fireEvent.change(editor(), { target: { value: 'after' } });
    const before = socket.sent.length;
    fireEvent.keyDown(editor(), { key: 'Enter', keyCode: 229 });
    fireEvent.keyDown(editor(), { key: 'Escape', keyCode: 229 });
    act(() => setMedia(TOUCH));
    fireEvent.keyDown(editor(), { key: 'Enter' });
    expect(socket.sent).toHaveLength(before);
    expect(editor()).toHaveValue('after');
    act(() => setMedia());
    fireEvent.keyDown(editor(), { key: 'Enter' });
    expect(socket.request.command).toMatchObject({ type: 'editMessage', body: 'after' });
  });

  it('completes a mention, labels mentions, and counts the bytes of a message', async () => {
    const channel = text('t', 'general', { unread: 2, mentions: 1, notificationMode: 'mentions' });
    const { socket } = await openGroups(group({ members: crew, channels: [channel] }));
    socket.page([message('m', { body: 'Hey @' + you, mentioned: true })]);
    expect(within(article('Hey')).getByText('Mentioned you')).toBeVisible();
    write('é'.repeat(1536));
    expect(button('Send')).toBeVisible();
    write('é'.repeat(1536) + 'a');
    expect(screen.queryByRole('button', { name: 'Send' })).toBeNull();
    expect(screen.getByRole('alert')).toHaveTextContent('Too long');
    expect(composer()).toHaveAccessibleDescription('Too long by 1. Shorten it to send it.');
    // Nobody has to know the limit before.
    write('a'.repeat(3072));
    expect(composer()).toHaveAccessibleDescription('Visible to everyone in Weekend crew, now and later');

    const type = (value: string) => {
      fireEvent.change(composer(), { target: { value, selectionStart: value.length, selectionEnd: value.length } });
    };
    type('Hi @ma');
    const list = screen.getByRole('listbox', { name: 'Mention someone' });
    expect(within(list).getByRole('option', { name: /Mara/ })).toHaveAttribute('aria-selected', 'true');
    fireEvent.keyDown(composer(), { key: 'Enter', keyCode: 229 });
    expect(composer()).toHaveValue('Hi @ma');
    fireEvent.keyDown(composer(), { key: 'Enter' });
    // People see a name, and the server gets the code behind it.
    expect(composer()).toHaveValue('Hi @Mara ');
    expect(screen.queryByRole('listbox')).toBeNull();

    press(button('Notifications'));
    press(screen.getByRole('menuitemradio', { name: 'Muted' }));
    expect(socket.request.command).toEqual({ type: 'setNotifications', ...target, mode: 'muted' });
    socket.roster(group({ members: crew, channels: [{ ...channel, notificationMode: 'muted' }] }));
    const row = screen.getByRole('button', { name: /^general/ });
    expect(row).toHaveAccessibleDescription('Muted, 2 unread, 1 mention');
    expect(composer()).toHaveValue('Hi @Mara ');
  });
});

describe('Direct messages', () => {
  const shared = group({ members: crew });
  const dm = (state: 'incoming' | 'outgoing' | 'active' | 'archived', more = {}) =>
    direct(mara, state, { direct: { peer: mara, name: 'Mara', state, ...(state === 'archived' && { endedAt: Date.UTC(2026, 10, 5, 12) / 1000 }) }, ...more });
  const page = { type: 'history', groupId: 'dm-' + mara, channelId: 'messages' };

  it('asks a member, waits for the answer, and opens the conversation', async () => {
    const { socket } = await openGroups(shared);
    socket.page([]);
    press(button('Members'));
    press(within(screen.getByRole('complementary', { name: 'Members' })).getByRole('button', { name: /^Mara/ }));
    press(button('Message'));
    expect(socket.request.command).toEqual({ type: 'requestDirect', groupId: 'g', code: mara });
    socket.roster(dm('outgoing'), shared);
    await screen.findByRole('region', { name: 'Message request, Mara' });
    expect(screen.queryByRole('textbox')).toBeNull();
    press(button('Cancel request'));
    expect(socket.request.command).toEqual({ type: 'dismissDirect', id: 'dm-' + mara });
    socket.refuse('unavailable');
    expect(await screen.findByRole('alert')).toHaveTextContent(/The server is busy/);

    // They asked at the same moment, so now it is ours to answer.
    socket.push(dm('incoming'), shared);
    expect(button('Decline')).toBeEnabled();
    press(button('Accept'));
    expect(socket.request.command).toEqual({ type: 'acceptDirect', id: 'dm-' + mara });
    socket.roster(dm('active'), shared);
    expect(socket.request.command).toEqual(page);
    socket.page([]);
    expect(composer('Mara')).toHaveFocus();
    expect(screen.getByText(/You both, and whoever runs the server, can read them/)).toBeVisible();
    // A direct message is no group: nothing here to manage or to invite to.
    press(within(screen.getByRole('region', { name: 'Messages with Mara' })).getByRole('button', { name: 'More' }));
    expect(screen.getAllByRole('menuitem').map(item => item.textContent)).toEqual(['Copy friend code', 'End conversation', 'Block']);
  });

  it('puts the cursor into the conversation when the other person accepts', async () => {
    const { socket } = await openGroups(dm('outgoing'), shared);
    socket.page([]);
    press(screen.getByRole('link', { name: 'Home' }));
    press(within(screen.getByRole('navigation', { name: 'Home' })).getByRole('button', { name: 'Mara' }));
    expect(within(screen.getByRole('main')).getByText(/^Waiting for/)).toBeVisible();
    socket.push(dm('active'), shared);
    expect(composer('Mara')).toHaveFocus();
  });

  it('blocks only after a question, and takes the conversation away at once', async () => {
    const { socket, router } = await openGroups(shared, dm('active'));
    socket.page([]);
    act(() => { void router.navigate('/'); });
    press(within(screen.getByRole('navigation', { name: 'Home' })).getAllByRole('button', { name: /^Mara/ })[0]!);
    socket.page([message('m', { body: 'Between us' })]);
    write('Private', 'Mara');
    const menu = () => within(screen.getByRole('region', { name: 'Messages with Mara' })).getByRole('button', { name: 'More' });
    const before = socket.sent.length;
    pick('Block', menu());
    press(button('Cancel'));
    expect(socket.sent).toHaveLength(before);
    pick('Block', menu());
    press(button('Block Mara'));
    expect(socket.request.command).toEqual({ type: 'block', code: mara });
    expect(screen.queryByText('Between us')).toBeNull();
    socket.ok({ type: 'blocks', codes: [mara] });
    expect(screen.queryByRole('region', { name: 'Messages with Mara' })).toBeNull();
    expect(screen.queryByRole('textbox', { name: /^Message Mara/ })).toBeNull();
  });

  it('opens an archive only when asked, shows nothing to change in it, and asks before erasing', async () => {
    const { socket, router } = await openGroups(shared, dm('active'));
    socket.page([]);
    act(() => { void router.navigate('/'); });
    press(within(screen.getByRole('navigation', { name: 'Home' })).getAllByRole('button', { name: /^Mara/ })[0]!);
    const retained = [message('m', { author: you, body: 'Retained', revision: 1 })];
    socket.page(retained);
    write('Private draft', 'Mara');
    socket.push(dm('active', { channels: [text('messages', 'messages', { unread: 1 })] }), shared);
    const late = socket.request;
    expect(late.command).toEqual(page);
    socket.push(dm('archived'), shared);
    socket.page(retained);
    expect(screen.queryByText('Retained')).toBeNull();
    expect(screen.queryByDisplayValue('Private draft')).toBeNull();
    expect(screen.getByRole('heading', { name: 'This conversation ended' })).toBeVisible();
    expect(screen.getByText(/It ended on November 5, 2026/)).toBeVisible();

    press(button('Read messages'));
    expect(socket.request.command).toEqual(page);
    socket.page(retained, { hasOlder: true });
    expect(screen.getByRole('region', { name: 'Archived messages with Mara' })).toBeVisible();
    expect(screen.getByText('Retained')).toBeVisible();
    expect(button('Earlier messages')).toBeVisible();
    expect(screen.queryByRole('textbox')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Notifications' })).toBeNull();
    const before = socket.sent.length;
    const menu = () => within(screen.getByRole('region', { name: 'Archived messages with Mara' })).getByRole('button', { name: 'More' });
    press(menu());
    expect(screen.getAllByRole('menuitem').map(item => item.textContent)).toEqual(['Erase messages']);
    press(screen.getByRole('menuitem', { name: 'Erase messages' }));
    press(button('Cancel'));
    expect(socket.sent).toHaveLength(before);
    pick('Erase messages', menu());
    press(button('Erase messages'));
    expect(socket.request.command).toEqual({ type: 'eraseArchive', id: 'dm-' + mara });
    expect(screen.queryByText('Retained')).toBeNull();
  });

  it('stays where it is when a message elsewhere reorders the list', async () => {
    const other = (unread: number) => direct(dan, 'active', { direct: { peer: dan, name: 'Dan', state: 'active' }, channels: [text('messages', 'messages', { unread })] });
    const { socket, router } = await openGroups(shared, dm('active'), other(0));
    socket.page([]);
    act(() => { void router.navigate('/'); });
    const home = within(screen.getByRole('navigation', { name: 'Home' }));
    press(home.getAllByRole('button', { name: /^Mara/ })[0]!);
    socket.page([message('m', { body: 'Between us' })]);
    write('Half a sentence', 'Mara');
    const field = composer('Mara');
    const list = screen.getByRole('list', { name: 'Messages' });
    act(() => field.focus());
    field.setSelectionRange(4, 9);
    socket.push(other(3), dm('active'), shared);
    expect(within(screen.getByRole('navigation', { name: 'Home' })).getByRole('button', { name: 'Dan' })).toHaveAccessibleDescription(/3/);
    expect(composer('Mara')).toBe(field);
    expect(screen.getByRole('list', { name: 'Messages' })).toBe(list);
    expect(field).toHaveValue('Half a sentence');
    expect(field).toHaveFocus();
    expect([field.selectionStart, field.selectionEnd]).toEqual([4, 9]);
  });
});

describe('Losing a place', () => {
  it('says that the group is gone and leads home, and forgets what was written there', async () => {
    const { socket } = await openGroups(news(0));
    socket.page([message('m', { body: 'Hello' })]);
    write('Too late');
    socket.push();
    expect(screen.queryByText('Hello')).toBeNull();
    expect(screen.getByRole('heading', { name: 'You’re no longer in this group' })).toBeVisible();
    expect(screen.queryByRole('textbox')).toBeNull();
    socket.push(news(0));
    socket.page([]);
    press(button('Go to Home'));
    expect(await screen.findByRole('heading', { name: 'Home' })).toBeVisible();
  });

  it('moves on to the next channel when someone deletes the one on screen, and says so once', async () => {
    const both = group({ members: crew, channels: [text('t', 'general'), text('p', 'plans')] });
    const { socket } = await openGroups(both);
    socket.page([message('m', { body: 'Hello' })]);
    write('In general');
    press(screen.getByRole('button', { name: 'plans' }));
    socket.page([message('n', { body: 'Friday?' })]);
    write('In plans', '#plans');
    socket.push(group({ members: crew, channels: [text('t', 'general')] }));
    expect(screen.getByText('#plans was deleted.')).toBeVisible();
    expect(screen.queryByText('Friday?')).toBeNull();
    // Another conversation keeps what is its own.
    expect(composer()).toHaveValue('In general');
    press(button('OK'));
    expect(screen.queryByText('#plans was deleted.')).toBeNull();
  });
});
