import { act, fireEvent, screen, within } from '@testing-library/react';
import { openAt, openGroups, pick, settled, travel } from '@/testing/app';
import { dan, direct, group, type GroupsSocket, invitation, mara, member, message, stubInvitation, stubServer, text, you } from '@/testing/groups-server';
import { PHONE, setMedia } from '@/testing/media';
import { press } from '@/testing/press';

const members = [member(you, { role: 'owner' }), member(mara, { name: 'Mara' }), member(dan, { name: 'Dan', role: 'moderator' })];
const crew = group({ members, channels: [text('t', 'general'), text('n', 'news')] });
const books = group({ id: 'b', name: 'Book club' });

const button = (name: string) => screen.getByRole('button', { name });
/** One question for the group, whichever way leads to it. */
const asks = () => screen.getByRole<HTMLInputElement>('switch', { name: 'Show when I’m online or in a call' });
/** What tells the members of a group that this device may be seen, or not. */
const seenIn = (groupId: string, visible = true) => ({ type: 'setPresence', groupId, visible, includeVoice: visible });
const nav = (name: string) => within(screen.getByRole('navigation', { name }));
const menu = () => nav('Weekend crew').getByRole('button', { name: 'Weekend crew' });
const dialog = (name: string) => within(screen.getByRole('dialog', { name }));
const heading = () => screen.getByRole('heading', { level: 1 }).textContent;
const sections = () => nav('Settings of Weekend crew').getAllByRole('button').map(item => item.textContent).filter(name => !name.startsWith('Back'));
const type = (name: string, value: string) => fireEvent.change(screen.getByLabelText(name), { target: { value } });

/** The settings of the group, at one of their sections. */
async function openSettings(section: string, own = crew) {
  const app = await openGroups(own);
  app.socket.page([]);
  pick('Group settings', menu());
  press(nav('Settings of Weekend crew').getByRole('button', { name: section }));
  return app;
}

beforeEach(stubServer);
afterEach(() => {
  setMedia();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('Adding a group', () => {
  const field = () => screen.getByLabelText('Invitation link or code');
  const review = () => within(screen.getByRole('region', { name: 'Invitation' }));
  const add = () => press(nav('Main navigation').getByRole('button', { name: 'Add a group' }));
  const waits = (socket: GroupsSocket, command: object) => vi.waitFor(() => expect(socket.request.command).toEqual(command));
  const redeem = { type: 'redeem', token: invitation };

  /** Pastes an invitation of Mara, up to what it says. */
  async function paste(what = invitation) {
    fireEvent.change(field(), { target: { value: what } });
    press(button('Continue'));
    await review().findByRole('button', { name: 'Join group' });
  }

  beforeEach(() => { stubInvitation({ id: 'offered', group: 'Book club', members: 5, full: false, from: 'Mara' }); });

  it('shows whose invitation it is before anything is sent, and opens the group of an accepted one', async () => {
    const { socket } = await openGroups(crew);
    socket.page([]);
    add();
    const { length } = socket.sent;
    await paste(window.location.origin + '/join#' + invitation);
    expect(review().getByRole('heading', { level: 2 })).toHaveTextContent('Mara invited you to Book club');
    expect(review().getByText('5 members')).toBeVisible();
    expect(socket.sent).toHaveLength(length);
    press(button('Join group'));
    await waits(socket, redeem);
    // A second click has nothing left to do.
    expect(button('Join group')).toHaveAttribute('aria-busy', 'true');
    press(button('Join group'));
    socket.refuse('rateLimited');
    expect(await review().findByRole('alert')).toHaveTextContent(/Too many requests/);
    expect(socket.commands.filter(({ type }) => type === 'redeem')).toHaveLength(1);
    press(button('Join group'));
    await vi.waitFor(() => expect(socket.commands.filter(({ type }) => type === 'redeem')).toHaveLength(2));
    socket.roster(crew, books);
    expect(await screen.findByRole('navigation', { name: 'Book club' })).toBeVisible();
    socket.roster(crew, { ...books, showPresence: true });
    expect(socket.request.command).toEqual({ type: 'history', groupId: 'b', channelId: 't' });
    add();
    expect(field()).toHaveValue('');
  });

  it('opens one that a friend put into a message, and keeps its code out of sight', async () => {
    const { socket } = await openGroups(crew);
    const link = window.location.origin + '/join#' + invitation;
    socket.page([message('m', { body: 'Come in: ' + link })]);
    const { length } = socket.sent;
    const open = await screen.findByRole('link', { name: 'Open invitation' });
    expect(open).toHaveAttribute('href', link);
    expect(document.body).not.toHaveTextContent(invitation);
    press(open);
    expect(await review().findByRole('heading', { level: 2 })).toHaveTextContent('Mara invited you to Book club');
    expect(socket.commands.slice(-1)).not.toContainEqual(redeem);
    expect(socket.sent.slice(length).join()).not.toContain(invitation);
    expect(window.location.href).not.toContain(invitation);
  });

  it('goes back to the field without a trace, and says when an invitation is used up', async () => {
    const { socket } = await openGroups(crew);
    socket.page([]);
    add();
    await paste();
    expect(nav('Main navigation').getByRole('button', { name: 'Add a group' })).toHaveAttribute('aria-current', 'page');
    expect(JSON.stringify([window.location.href, window.history.state, { ...localStorage }, { ...sessionStorage }])).not.toContain(invitation);
    await travel(() => press(button('Not now')));
    expect(field()).toHaveValue('');
    stubInvitation();
    fireEvent.change(field(), { target: { value: invitation } });
    press(button('Continue'));
    expect(await review().findByRole('heading', { name: 'This invitation no longer works' })).toHaveFocus();
    expect(review().getByText('Each one is for one person and a limited time. Ask for a new one.')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Join group' })).toBeNull();
    await travel(() => press(button('Back')));
    expect(field()).toBeVisible();
  });

  it('says what else was pasted, and where that leads', async () => {
    const open = vi.spyOn(window, 'open').mockReturnValue(null);
    await openGroups();
    for (const [value, hint] of [
      ['https://friends.example/join#' + invitation, 'This invitation is for friends.example. It opens in a new tab.'],
      ['https://friends.example/r/one#secret', 'This is a link to a room on friends.example.'],
      [window.location.origin + '/r/one#secret', 'This is a link to a room.'],
      [window.location.origin + '/link#K7QM4RTX9P', 'This link brings in the groups of another device.'],
    ] as const) {
      fireEvent.change(field(), { target: { value } });
      expect(field()).toHaveAccessibleDescription(hint);
    }
    fireEvent.change(field(), { target: { value: 'https://friends.example/join#' + invitation } });
    press(button('Continue'));
    expect(open).toHaveBeenCalledWith('https://friends.example/join#' + invitation, '_blank', 'noopener');
    expect(heading()).toBe('Add a group');
    for (const value of ['invite', invitation.slice(1), window.location.origin + '/join#' + invitation.slice(1)]) {
      fireEvent.change(field(), { target: { value } });
      expect(field()).toHaveAccessibleDescription('You see the group before you join it.');
      press(button('Continue'));
      expect(field()).toHaveAccessibleDescription(/That isn’t a whole invitation/);
    }
  });

  it('leaves someone alone who went elsewhere before the group came', async () => {
    const { socket } = await openGroups(crew);
    socket.page([]);
    add();
    await paste();
    press(button('Join group'));
    await waits(socket, redeem);
    press(nav('Main navigation').getByRole('link', { name: 'Home' }));
    await settled();
    socket.roster(crew, books);
    await settled();
    expect(window.location.pathname).toBe('/');
    expect(heading()).toBe('Home');
    // What they chose about being seen still counts.
    expect(socket.request.command).toEqual(seenIn('b'));
    press(nav('Main navigation').getByRole('button', { name: 'Book club' }));
    expect(screen.getByRole('navigation', { name: 'Book club' })).toBeVisible();
  });

  it('tells someone who went elsewhere that joining failed', async () => {
    const { socket } = await openGroups(crew);
    socket.page([]);
    add();
    await paste();
    press(button('Join group'));
    await waits(socket, redeem);
    press(nav('Main navigation').getByRole('link', { name: 'Home' }));
    await settled();
    socket.refuse('unavailable');
    expect(await screen.findByRole('alert')).toHaveTextContent('Your last change didn’t go through.');
  });

  it('asks whether members may see when someone is online, and applies it to the new group only', async () => {
    const { socket } = await openGroups(crew);
    socket.page([]);
    add();
    await paste();
    expect(asks()).toBeChecked();
    press(button('Join group'));
    // The server only knows the code.
    await waits(socket, redeem);
    socket.roster(crew, books);
    await settled();
    expect(socket.commands.filter(({ type }) => type === 'setPresence')).toEqual([seenIn('b')]);
  });

  it('keeps someone hidden who asks for that, whether they join a group or create one', async () => {
    const { socket } = await openGroups(crew);
    socket.page([]);
    add();
    press(asks());
    expect(asks()).not.toBeChecked();
    type('Group name', 'Book club');
    press(button('Create'));
    socket.roster(crew, books);
    await settled();
    expect(socket.request.command).toEqual({ type: 'history', groupId: 'b', channelId: 't' });
    socket.page([]);
    add();
    await paste();
    press(asks());
    press(button('Join group'));
    await waits(socket, redeem);
    socket.roster(crew, books, group({ id: 'c', name: 'Climbing' }));
    await waits(socket, { type: 'history', groupId: 'c', channelId: 't' });
    expect(socket.commands.filter(({ type }) => type === 'setPresence')).toEqual([]);
  });

  it('says so when a new group could not be told', async () => {
    const { socket } = await openGroups(crew);
    socket.page([]);
    add();
    await paste();
    press(button('Join group'));
    await waits(socket, redeem);
    socket.roster(crew, books);
    await waits(socket, seenIn('b'));
    socket.refuse('unavailable');
    expect(await screen.findByRole('alert')).toHaveTextContent('Your last change didn’t go through.');
  });

  it('shows an invitation while it is typed, and no keyboard changes or remembers it', async () => {
    await openGroups();
    expect(field()).toHaveAttribute('type', 'text');
    for (const [name, value] of [['autocapitalize', 'none'], ['autocorrect', 'off'], ['autocomplete', 'off'], ['spellcheck', 'false']]) {
      expect(field()).toHaveAttribute(name!, value);
    }
    expect(screen.getByLabelText('Group name')).not.toHaveAttribute('autocapitalize');
  });

  it('creates a group and opens it, unless the server leaves that to someone else', async () => {
    const { socket } = await openGroups();
    type('Group name', '  Weekend crew ');
    press(button('Create'));
    expect(socket.request.command).toEqual({ type: 'create', name: 'Weekend crew' });
    socket.receive({ ...socket.request, canCreateGroup: false, result: { type: 'ok', reply: { type: 'snapshot', groups: [crew] } } });
    await settled();
    expect(heading()).toBe('general');
    expect(socket.request.command).toEqual(seenIn('g'));
    socket.roster(crew);
    socket.page([]);
    add();
    expect(screen.queryByLabelText('Group name')).toBeNull();
    expect(screen.getByText(/Whoever runs this server decides who can create one/)).toBeVisible();
    expect(screen.getByRole('link', { name: 'Server and network' })).toHaveAttribute('href', '/settings/server');
  });
});

describe('A message request', () => {
  const dm = (state: 'incoming' | 'outgoing') => direct(mara, state);
  const page = () => within(screen.getByRole('region', { name: 'Message request, Mara' }));
  async function openRequest(state: 'incoming' | 'outgoing') {
    const app = await openAt('/', dm(state), crew);
    press(screen.getAllByRole('button', { name: 'Mara' })[0]!);
    return app;
  }

  it('says who asks and how you know them, and blocks only after a question', async () => {
    const { socket } = await openRequest('incoming');
    expect(page().getByRole('heading', { level: 2 })).toHaveTextContent('Mara wants to message you');
    expect(page().getByText(/You’re both in/)).toHaveTextContent('You’re both in Weekend crew.');
    // Anybody can call themselves Mara.
    expect(page().getByRole('button', { name: 'Copy friend code' })).toHaveTextContent(mara);
    expect(page().getByText(/Whoever runs it can read them/)).toBeVisible();
    pick('Block', page().getByRole('button', { name: 'More' }));
    press(dialog('Block Mara?').getByRole('button', { name: 'Block Mara' }));
    expect(socket.request.command).toEqual({ type: 'block', code: mara });
  });

  it('declines and accepts with buttons that wait for each other, and says why it failed', async () => {
    const { socket } = await openRequest('incoming');
    press(page().getByRole('button', { name: 'Decline' }));
    expect(socket.request.command).toEqual({ type: 'dismissDirect', id: 'dm-' + mara });
    expect(page().getByRole('button', { name: 'Accept' })).toBeDisabled();
    socket.refuse('unavailable');
    expect(await page().findByRole('alert')).toHaveTextContent(/The server is busy/);
    press(page().getByRole('button', { name: 'Accept' }));
    expect(socket.request.command).toEqual({ type: 'acceptDirect', id: 'dm-' + mara });
  });

  it('waits for the other person, and takes the request back', async () => {
    const { socket } = await openRequest('outgoing');
    expect(page().getByRole('heading', { level: 2 })).toHaveTextContent('Waiting for Mara to accept');
    expect(page().queryByRole('button', { name: 'Accept' })).toBeNull();
    press(page().getByRole('button', { name: 'Cancel request' }));
    expect(socket.request.command).toEqual({ type: 'dismissDirect', id: 'dm-' + mara });
  });
});

describe('Being seen in a group', () => {
  const members = () => within(screen.getByRole('complementary', { name: 'Members' }));
  const part = (name: string) => within(members().getByRole('group', { name }));
  /** The people that a part of the list shows, in order. */
  const people = (name: string) => part(name).getAllByRole('button').filter(item => item.getAttribute('aria-haspopup') === 'dialog').map(item => item.textContent);
  const card = (name: string) => screen.getByRole('dialog', { name });
  const online = (code: string, yes = true) => crew.members.map(item => item.code === code ? { ...item, online: yes } : item);
  async function openMembers(own: typeof crew) {
    const { socket } = await openGroups(own);
    socket.page([]);
    press(button('Members'));
    return socket;
  }

  it('tells someone who is hidden, and lets them change it on their own card', async () => {
    const calls = { ...crew, voiceEnabled: true };
    const socket = await openMembers(calls);
    const row = part('Offline, 3').getByRole('button', { name: /\(you\)/ });
    expect(row).toHaveAccessibleDescription(/Others see you as offline/);
    press(row);
    expect(asks()).not.toBeChecked();
    expect(asks()).toHaveAccessibleDescription('Others see you as offline.');
    press(asks());
    expect(socket.request.command).toEqual(seenIn('g'));
    socket.roster({ ...calls, showPresence: true, showVoice: true, members: online(you) });
    await settled();
    // The card stays for as long as someone uses it, and so does its row.
    expect(card('Me')).toBeVisible();
    expect(asks()).toBeChecked();
    expect(people('Offline, 3')).toHaveLength(3);
    fireEvent.keyDown(card('Me'), { key: 'Escape' });
    act(() => { screen.getByRole<HTMLElement>('textbox', { name: 'Message #general' }).focus(); });
    expect(people('Online, 1')).toEqual(['Me(you)']);
  });

  it('is one choice in the menu of the group, which settings split in two', async () => {
    const shown = { ...crew, voiceEnabled: true, showPresence: true, showVoice: false };
    const { socket } = await openGroups(shown);
    socket.page([]);
    press(menu());
    const item = screen.getByRole('menuitemcheckbox', { name: 'Show when I’m online or in a call' });
    expect(item).not.toBeChecked();
    press(item);
    expect(socket.request.command).toEqual(seenIn('g'));
    socket.roster({ ...shown, showVoice: true });
    await settled();
    pick('Group settings', menu());
    expect(screen.getByRole('switch', { name: 'Show me as online' })).toBeChecked();
    expect(screen.getByRole('switch', { name: 'Show which call I’m in' })).toBeChecked();
  });

  it('keeps a card open while its person comes and goes', async () => {
    const is = (yes: boolean) => ({ ...crew, members: online(mara, yes) });
    const socket = await openMembers(is(true));
    press(part('Online, 1').getByRole('button', { name: 'Mara' }));
    const open = card('Mara');
    socket.push(is(false));
    expect(card('Mara')).toBe(open);
    socket.push(is(true));
    socket.push(is(false));
    fireEvent.keyDown(open, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'Mara' })).toBeNull();
    expect(part('Online, 1').getByRole('button', { name: 'Mara' })).toHaveFocus();
    act(() => { screen.getByRole<HTMLElement>('textbox', { name: 'Message #general' }).focus(); });
    expect(people('Offline, 3')).toContain('Mara');
  });
});

describe('Inviting', () => {
  it('sends an invitation asked for during another request, with the chosen expiry', async () => {
    const { socket } = await openGroups(crew);
    socket.page([]);
    pick('Invite people', menu());
    act(() => { window.dispatchEvent(new Event('online')); });
    expect(socket.request.command).toEqual({ type: 'list' });
    const invite = dialog('Invite people');
    press(invite.getByRole('radio', { name: '1 hour' }));
    press(invite.getByRole('button', { name: 'Create and copy' }));
    expect(invite.getByRole('button', { name: 'Create and copy' })).toHaveAttribute('aria-busy', 'true');
    expect(socket.request.command).toEqual({ type: 'list' });
    socket.roster(crew);
    expect(socket.request.command).toEqual({ type: 'createInvite', groupId: 'g', ttlSeconds: 3600 });
  });

  it('is done with Enter on the expiry, once at a time', async () => {
    const { socket } = await openGroups(crew);
    socket.page([]);
    pick('Invite people', menu());
    const expiry = dialog('Invite people').getByRole<HTMLInputElement>('radio', { name: '7 days' });
    press(expiry);
    // What the browser does for Enter in a field of a form.
    const enter = () => act(() => expiry.form!.requestSubmit());
    enter();
    expect(socket.request.command).toEqual({ type: 'createInvite', groupId: 'g', ttlSeconds: 604_800 });
    const { length } = socket.sent;
    enter();
    expect(socket.sent).toHaveLength(length);
  });

  it('shows the link once, and forgets it with the dialog or the group', async () => {
    let finish!: () => void;
    const writeText = vi.fn(() => new Promise<void>(resolve => { finish = resolve; }));
    vi.stubGlobal('navigator', Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } }));
    const { socket } = await openGroups(crew);
    socket.page([]);
    const link = window.location.origin + '/join#' + invitation;
    const shown = () => within(screen.getByRole('group', { name: 'Invitation link' }));
    const invite = async () => {
      pick('Invite people', menu());
      press(button('Create and copy'));
      socket.ok({ type: 'inviteCreated', groups: [crew], token: invitation, inviteId: 'aabbccdd' });
      await settled();
      expect(shown().getByText(link)).toBeVisible();
      expect(shown().getByRole('button', { name: 'Copy link' })).toBeEnabled();
    };
    await invite();
    expect(writeText).toHaveBeenCalledWith(link);
    press(button('Close'));
    expect(screen.queryByText(link)).toBeNull();
    await invite();
    socket.push();
    await act(async () => { finish(); await Promise.resolve(); });
    expect(screen.queryByText(link)).toBeNull();
    expect(screen.queryByText(/^Copied[. ]/)).toBeNull();
    expect(screen.queryByRole('button', { name: 'Create another' })).toBeNull();
  });
});

describe('An invitation that comes too late', () => {
  it('is neither copied nor shown', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('navigator', Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } }));
    const { socket } = await openGroups(crew);
    socket.page([]);
    pick('Invite people', menu());
    press(button('Create and copy'));
    press(button('Close'));
    socket.ok({ type: 'inviteCreated', groups: [crew], token: invitation, inviteId: 'aabbccdd' });
    await settled();
    pick('Invite people', menu());
    expect(button('Create and copy')).toBeEnabled();
    expect(screen.queryByRole('group', { name: 'Invitation link' })).toBeNull();
    expect(screen.queryByText(text => text.includes(invitation))).toBeNull();
    expect(writeText).not.toHaveBeenCalled();
  });
});

describe('Group settings', () => {
  it('offers the sections that the role allows, and leads back to the conversation', async () => {
    const { socket } = await openSettings('Members', { ...crew, members: [member(you), member(mara, { name: 'Mara', role: 'owner' })] });
    expect(sections()).toEqual(['Overview', 'Members']);
    expect(screen.queryByRole('button', { name: 'Options for Me' })).toBeNull();
    press(button('Options for Mara'));
    expect(screen.getAllByRole('menuitem').map(item => item.textContent)).toEqual(['Block']);
    fireEvent.keyDown(screen.getByRole('menuitem'), { key: 'Escape' });
    press(nav('Settings of Weekend crew').getByRole('button', { name: 'Overview' }));
    expect(screen.getByText(/owns this group/)).toHaveTextContent('Mara owns this group.');
    expect(screen.queryByLabelText('Group name')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Delete group' })).toBeNull();
    expect(button('Leave group')).toBeEnabled();
    await travel(() => { fireEvent.keyDown(document.body, { key: 'Escape' }); });
    expect(heading()).toBe('general');
    // The role can change while the section is open.
    socket.push({ ...crew, members: [member(you, { role: 'moderator' }), member(mara, { name: 'Mara', role: 'owner' })] });
    expect(nav('Weekend crew').getByRole('button', { name: 'Add a text channel' })).toBeEnabled();
    pick('Group settings', menu());
    expect(sections()).toEqual(['Overview', 'Channels', 'Members', 'Invitations', 'Banned']);
  });

  it('is a page of its own on a phone, between the group and each section', async () => {
    setMedia(PHONE);
    await openGroups(crew);
    pick('Group settings', menu());
    expect(heading()).toBe('Group settings');
    press(nav('Settings of Weekend crew').getByRole('button', { name: 'Members' }));
    expect(heading()).toBe('Members');
    await travel(() => press(button('Back')));
    expect(heading()).toBe('Group settings');
    press(button('Back'));
    await settled();
    expect(nav('Weekend crew').getByRole('button', { name: 'general' })).toBeVisible();
  });

  it('mentions calls only on a server without them, and says who can change that', async () => {
    const { socket } = await openSettings('Overview');
    expect(screen.getByText('Calls aren’t available')).toBeVisible();
    expect(screen.getByText('Whoever runs the server can turn them on.')).toBeVisible();
    socket.push({ ...crew, voiceEnabled: true });
    expect(screen.queryByText(/^Calls/)).toBeNull();
  });

  it('renames a channel with Enter, but not with the Enter that ends a composition', async () => {
    const { socket } = await openSettings('Channels');
    pick('Rename', button('Options for news'));
    const field = screen.getByRole('textbox', { name: 'Channel name' });
    const before = socket.sent.length;
    fireEvent.change(field, { target: { value: 'ニュース' } });
    fireEvent.keyDown(field, { key: 'Enter', keyCode: 229 });
    expect(socket.sent).toHaveLength(before);
    fireEvent.keyDown(field, { key: 'Enter' });
    expect(socket.request.command).toEqual({ type: 'renameChannel', groupId: 'g', channelId: 'n', name: 'ニュース' });
    socket.refuse('conflict');
    await settled();
    expect(screen.getByRole('alert')).toHaveTextContent('There is already a channel with that name.');
    expect(field).toHaveValue('ニュース');
    // Esc ends the renaming and nothing else.
    fireEvent.keyDown(field, { key: 'Escape' });
    expect(heading()).toBe('Channels');
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByRole('textbox', { name: 'Channel name' })).toBeNull();
    await act(() => new Promise(resolve => { requestAnimationFrame(resolve); }));
    expect(button('Options for news')).toHaveFocus();
  });

  it('adds one channel after another, and asks before one is deleted', async () => {
    const { socket } = await openSettings('Channels');
    pick('Delete channel', button('Options for news'));
    expect(dialog('Delete #news?').getByText(/Everyone loses its messages and files/)).toBeVisible();
    press(dialog('Delete #news?').getByRole('button', { name: 'Delete channel' }));
    expect(socket.request.command).toEqual({ type: 'deleteChannel', groupId: 'g', channelId: 'n' });
    const rest = { ...crew, channels: [text('t', 'general')] };
    socket.roster(rest);
    await settled();
    expect(screen.queryByRole('dialog')).toBeNull();
    // It was your own doing, so nobody has to tell you.
    expect(screen.queryByText(/was deleted/)).toBeNull();
    const field = screen.getByLabelText('New text channel');
    type('New text channel', 'plans');
    fireEvent.keyDown(field, { key: 'Enter' });
    expect(socket.request.command).toEqual({ type: 'createChannel', groupId: 'g', name: 'plans', kind: 'text' });
    socket.roster({ ...rest, channels: [...rest.channels, text('p', 'plans')] });
    await settled();
    // Whoever sets up a group adds several. The field is ready for the next one.
    expect(heading()).toBe('Channels');
    expect(button('Options for plans')).toBeVisible();
    expect(field).toHaveValue('');
    expect(field).toHaveFocus();
    type('New voice channel', 'Lounge');
    press(within(screen.getByRole('region', { name: 'Voice channels' })).getByRole('button', { name: 'Add' }));
    expect(socket.request.command).toEqual({ type: 'createChannel', groupId: 'g', name: 'Lounge', kind: 'voice' });
  });

  it('shows why a channel was not added, also at the lower edge of the window', async () => {
    const shown: Element[] = [];
    Element.prototype.scrollIntoView = function (this: Element) { shown.push(this); };
    try {
      const { socket } = await openSettings('Channels');
      type('New text channel', 'general');
      fireEvent.keyDown(screen.getByLabelText('New text channel'), { key: 'Enter' });
      socket.refuse('conflict');
      await settled();
      expect(shown).toHaveLength(1);
      expect(shown[0]).toContainElement(screen.getByRole('alert'));
      expect(screen.getByLabelText('New text channel')).toHaveValue('general');
    } finally {
      Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
    }
  });

  it('opens a text channel that is added beside the conversation', async () => {
    const { socket } = await openGroups(crew);
    socket.page([]);
    press(button('Add a text channel'));
    type('Channel name', 'plans');
    press(dialog('Add a channel').getByRole('button', { name: 'Add channel' }));
    expect(socket.request.command).toEqual({ type: 'createChannel', groupId: 'g', name: 'plans', kind: 'text' });
    socket.roster({ ...crew, channels: [...crew.channels, text('p', 'plans')] });
    await settled();
    expect(heading()).toBe('plans');
    expect(socket.request.command).toEqual({ type: 'history', groupId: 'g', channelId: 'p' });
  });

  it('asks before someone gets or loses anything, and says what that is', async () => {
    const { socket } = await openSettings('Members');
    const before = socket.sent.length;
    for (const [who, item, title, lost, confirm, command] of [
      ['Mara', 'Make moderator', 'Make Mara a moderator?', /invite, remove and ban/, 'Make moderator', { type: 'setRole', code: mara, role: 'moderator' }],
      ['Dan', 'Remove as moderator', 'Remove Dan as moderator?', /Invitations they made stop working/, 'Remove moderator', { type: 'setRole', code: dan, role: 'member' }],
      ['Mara', 'Give ownership', 'Give Weekend crew to Mara?', /Only they can undo it/, 'Give ownership', { type: 'transfer', code: mara }],
      ['Mara', 'Remove from group', 'Remove Mara?', /need a new invitation/, 'Remove Mara', { type: 'kick', code: mara }],
      ['Mara', 'Ban from group', 'Ban Mara?', /even with an invitation/, 'Ban Mara', { type: 'ban', code: mara }],
    ] as const) {
      pick(item, button('Options for ' + who));
      expect(dialog(title).getByText(lost)).toBeVisible();
      press(dialog(title).getByRole('button', { name: 'Cancel' }));
      expect(socket.sent).toHaveLength(before);
      expect(button('Options for ' + who)).toHaveFocus();
      pick(item, button('Options for ' + who));
      press(dialog(title).getByRole('button', { name: confirm }));
      expect(socket.request.command).toEqual({ ...command, groupId: 'g' });
      socket.refuse('conflict');
      await settled();
      expect(dialog(title).getByRole('alert')).toHaveTextContent('Something changed in the meantime.');
      press(dialog(title).getByRole('button', { name: 'Cancel' }));
      socket.sent.length = before;
    }
  });

  it('gives the group away from its overview, to someone who is still in it', async () => {
    const { socket } = await openSettings('Overview');
    press(button('Choose a member'));
    const give = dialog('Give Weekend crew to someone else?');
    expect(give.getByText(/you become a member/)).toBeVisible();
    expect(give.getByRole('button', { name: 'Give ownership' })).toBeDisabled();
    expect(give.getAllByRole('option').map(option => option.textContent)).toEqual(['Choose a member', 'Dan, ' + dan, 'Mara, ' + mara]);
    type('New owner', mara);
    socket.push({ ...crew, members: crew.members.filter(({ code }) => code !== mara) });
    expect(give.getByRole('button', { name: 'Give ownership' })).toBeDisabled();
    type('New owner', dan);
    press(give.getByRole('button', { name: 'Give ownership' }));
    expect(socket.request.command).toEqual({ type: 'transfer', groupId: 'g', code: dan });
    socket.roster({ ...crew, members: [member(you), member(dan, { name: 'Dan', role: 'owner' })] });
    await settled();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(sections()).toEqual(['Overview', 'Members']);
    expect(button('Leave group')).toBeEnabled();
  });

  it('lists whoever looks after the group first, and finds one of many by name or code', async () => {
    const codes = Array.from({ length: 12 }, (_, index) => 'clr-P' + String(index).padStart(3, '0') + '-QQQQ');
    const many = { ...crew, members: [...codes.map((code, index) => member(code, { name: 'Person ' + (12 - index) })), ...members] };
    await openSettings('Members', many);
    const listed = () => screen.getAllByRole('button', { name: /^Options for / }).map(item => item.getAttribute('aria-label')!.replace('Options for ', ''));
    expect(listed()).toEqual(['Dan', 'Mara', ...Array.from({ length: 12 }, (_, index) => 'Person ' + (index + 1))]);
    const search = screen.getByRole('searchbox', { name: 'Search members' });
    expect(search).toHaveAttribute('placeholder', 'Search 15 members');
    type('Search members', 'mar');
    expect(listed()).toEqual(['Mara']);
    type('Search members', 'p003');
    expect(listed()).toEqual(['Person 9']);
    type('Search members', 'zoe');
    expect(screen.getByText(/Nobody here matches/)).toHaveTextContent('Nobody here matches “zoe”.');
    // Esc empties the search before it leaves the settings.
    fireEvent.keyDown(search, { key: 'Escape' });
    expect(listed()).toHaveLength(14);
    expect(heading()).toBe('Members');
  });

  it('lets people back in one after another, and says who is left', async () => {
    const bans = ['clr-GGGG-HHHH', 'clr-JJJJ-KKKK'];
    const { socket } = await openSettings('Banned', { ...crew, bans });
    press(button('Unban clr-GGGG-HHHH'));
    expect(socket.request.command).toEqual({ type: 'unban', groupId: 'g', code: 'clr-GGGG-HHHH' });
    socket.roster({ ...crew, bans: bans.slice(1) });
    await settled();
    expect(button('Unban clr-JJJJ-KKKK')).toHaveFocus();
    press(button('Unban clr-JJJJ-KKKK'));
    socket.roster(crew);
    await settled();
    expect(screen.getByText('Nobody is banned')).toBeVisible();
  });

  it('says until when an invitation works, and takes one back after a question', async () => {
    const minute = 60_000;
    const until = (minutes: number) => Math.floor((Date.now() + minutes * minute) / 1000);
    const invites = [{ id: 'later', expiresAt: until(30) }, { id: 'sooner', expiresAt: until(10) }, { id: 'over', expiresAt: until(-10) }];
    const { socket } = await openSettings('Invitations', { ...crew, invites });
    const open = within(screen.getByRole('region', { name: 'Open invitations' }));
    // The one that ends first stands first, and one that has ended is of no use to anyone.
    const [first, ...others] = open.getAllByRole('button', { name: /^Revoke the invitation that works until (today|tomorrow) at / });
    expect(others).toHaveLength(1);
    press(first!);
    expect(dialog('Revoke this invitation?').getByText(/^It works until (today|tomorrow) at [^.]+(\.m)?\. Once revoked, its link lets nobody in\.$/)).toBeVisible();
    press(dialog('Revoke this invitation?').getByRole('button', { name: 'Revoke invitation' }));
    expect(socket.request.command).toEqual({ type: 'revokeInvite', groupId: 'g', inviteId: 'sooner' });
    socket.roster(crew);
    await settled();
    expect(open.getByText('No open invitations.')).toBeVisible();
  });

  it('leaves a group for good only after a question, and then says nothing more about it', async () => {
    const { socket } = await openGroups({ ...crew, members: [member(you), member(mara, { name: 'Mara', role: 'owner' })] }, books);
    socket.page([]);
    pick('Leave group', menu());
    press(dialog('Leave Weekend crew?').getByRole('button', { name: 'Leave group' }));
    expect(socket.request.command).toEqual({ type: 'leave', groupId: 'g' });
    socket.roster(books);
    await settled();
    expect(screen.queryByText(/no longer in this group/)).toBeNull();
    expect(screen.queryByRole('navigation', { name: 'Weekend crew' })).toBeNull();
  });
});
