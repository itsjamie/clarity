import { act, fireEvent, screen, within } from '@testing-library/react';
import type { ChannelMessage, GroupSnapshot } from '@/generated/protocol';
import { contactsStore, identityStore, presenceStore } from '@/lib/presence/presence-service';
import { leftRooms } from '@/lib/rooms/left-rooms';
import { article, openApp, openAt, pick, settled, travel } from '@/testing/app';
import { dan, direct, group, GroupsSocket, identity, invitation, mara, member, message, playServer, stubInvitation, stubServer, text, voice, you } from '@/testing/groups-server';
import { PHONE, setMedia, TOUCH, WIDE } from '@/testing/media';
import { layMessages } from '@/testing/message-list';
import { press } from '@/testing/press';

const members = [member(you, { role: 'owner' }), member(mara, { name: 'Mara' })];
const crew = group({ members, channels: [text('t', 'general'), text('n', 'news')] });
const books = group({ id: 'b', name: 'Book club', members, channels: [text('u', 'general')] });
const kim = 'clr-GGGG-HHHH';

const button = (name: string) => screen.getByRole('button', { name });
const nav = (name: string) => within(screen.getByRole('navigation', { name }));
const heading = () => screen.getByRole('heading', { level: 1 }).textContent;
const writer = (name = '#general') => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Message ' + name });
const write = (value: string, field = writer()) => fireEvent.change(field, { target: { value } });
const historyList = () => document.querySelector<HTMLElement>('.history__scroll')!;

/** Lets the server that answers by itself catch up. */
async function calm() { for (let turn = 0; turn < 12; turn++) await settled(); }

async function open(path: string, groups: GroupSnapshot[], pages?: Record<string, ChannelMessage[]>) {
  const server = playServer(groups, pages);
  const app = openApp(path);
  await calm();
  return { ...app, server };
}

/** The search, with these words in it. */
function search(query: string) {
  fireEvent.keyDown(document.activeElement ?? document.body, { key: 'k', ctrlKey: true });
  const field = screen.getByRole('combobox', { name: 'Search' });
  fireEvent.change(field, { target: { value: query } });
  return field;
}
/** What a result says: its name, where it belongs and what is new there. */
const said = (option: HTMLElement) => Array.from(option.querySelectorAll('bdi, .ui-badge > .sr-only'), part => part.textContent).join(', ');
const options = () => screen.getAllByRole('option').map(said);
const chosen = () => said(screen.getByRole('option', { selected: true }));

beforeEach(stubServer);
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('One session', () => {
  it('keeps one connection and everything you were writing, whatever page you look at', async () => {
    await open('/groups', [crew], { t: [message('1', { body: 'Who is in?' }), message('2', { author: you, body: 'Count me in' })], n: [] });
    press(within(article('Who is in?')).getByRole('button', { name: 'Reply' }));
    write('I can bring snacks');
    fireEvent.change(screen.getByLabelText('Choose a file'), { target: { files: [new File(['list'], 'snacks.txt', { type: 'text/plain' })] } });
    pick('Edit', within(article('Count me in')).getByRole('button', { name: 'More actions' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Edit message' }), { target: { value: 'I’m in' } });
    press(nav('Weekend crew').getByRole('button', { name: 'news' }));
    await calm();
    write('Something else', writer('#news'));
    for (const [control, title] of [
      [() => nav('Main navigation').getByRole('link', { name: 'Home' }), 'Home'],
      [() => nav('Home').getByRole('link', { name: 'Friends' }), 'Friends'],
      [() => button('Settings'), 'Profile'],
    ] as const) {
      press(control());
      await calm();
      expect(heading()).toBe(title);
    }
    press(nav('Main navigation').getByRole('button', { name: 'Weekend crew' }));
    await calm();
    // Opening a group goes on where you were in it.
    expect(writer('#news')).toHaveValue('Something else');
    press(nav('Weekend crew').getByRole('button', { name: 'general' }));
    await calm();
    expect(writer()).toHaveValue('I can bring snacks');
    expect(screen.getByText(/^Replying to/)).toHaveTextContent('Replying to Mara: Who is in?');
    expect(screen.getByText('snacks.txt')).toBeVisible();
    expect(screen.getByRole('textbox', { name: 'Edit message' })).toHaveValue('I’m in');
    expect(GroupsSocket.all).toHaveLength(1);
  });

  it('puts nothing of a conversation into the address, the history entry or the storage', async () => {
    await open('/groups', [crew], { t: [message('1', { body: 'Who is in?' })] });
    write('private words');
    press(nav('Weekend crew').getByRole('button', { name: 'news' }));
    await calm();
    expect(window.location.href).toBe('http://localhost:3000/groups');
    const kept = JSON.stringify([window.history.state, { ...localStorage }, { ...sessionStorage }]);
    for (const secret of ['private', 'news', 'crew', '"n"', '"g"']) expect(kept).not.toContain(secret);
  });

  it('calls someone without a nickname by the name they share, everywhere', async () => {
    vi.spyOn(contactsStore, 'getSnapshot').mockReturnValue({ contacts: [{ code: mara, name: '', addedAt: 1, confirmed: true }] });
    const { router } = await open('/groups', [crew, direct(dan, 'incoming')], { t: [message('1', { body: 'Hello' })] });
    expect(article('Hello')).toHaveAccessibleName(/^Mara, /);
    press(button('Members'));
    expect(within(screen.getByRole('complementary', { name: 'Members' })).getByText('Mara')).toBeVisible();
    act(() => { void router.navigate('/friends'); });
    await calm();
    const page = within(screen.getByRole('main'));
    expect(page.getByText('Mara')).toBeVisible();
    // Nobody ever gave Dan a name, so there is his code and never a blank.
    expect(nav('Home').getByRole('button', { name: dan })).toBeVisible();
    search('eeee');
    expect(options()).toEqual([dan + ', Message request, 1 request']);
  });
});

describe('A second press before the first page shows', () => {
  it('goes where the last press leads', async () => {
    const { router } = await open('/groups', [crew], { t: [message('1')], n: [] });
    expect(heading()).toBe('general');
    const channel = button('general');
    act(() => {
      nav('Main navigation').getByRole('link', { name: 'Home' }).click();
      expect(window.location.pathname).toBe('/');
      channel.click();
    });
    await calm();
    expect(router.state.location.pathname).toBe('/groups');
    expect(heading()).toBe('general');
  });
});

it.each([['beside the page', WIDE], ['in the list of a phone', PHONE]])('says once why there are no groups, %s', async (_, size) => {
  setMedia(size);
  openApp('/groups');
  await GroupsSocket.last.signIn();
  GroupsSocket.last.refuse('forbidden');
  await settled();
  expect(screen.getAllByRole('alert')).toHaveLength(1);
  expect(button('Try again')).toBeVisible();
});

describe.each([['wide', WIDE], ['phone', PHONE]])('A server without groups (%s)', (_, size) => {
  const why = /^Groups aren’t turned on for this server\./;
  let has = false;
  beforeEach(() => {
    has = false;
    setMedia(size);
    vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(new Response(null, { status: has ? 200 : 404 }))));
  });

  it('says so on the page for groups, as no mistake, and has them as soon as it is turned on', async () => {
    openApp('/groups');
    act(() => GroupsSocket.last.close());
    await settled();
    expect(heading()).toBe('Add a group');
    const here = size === PHONE ? nav('Tabs').getByRole('button', { name: 'Groups' }) : nav('Main navigation').getByRole('button', { name: 'Add a group' });
    expect(here).toHaveAttribute('aria-current', 'page');
    expect(screen.getByText(why)).toBeVisible();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Try again' })).toBeNull();
    // The way out is still there.
    expect(nav(size === PHONE ? 'Tabs' : 'Home').getByRole('link', { name: 'Friends' })).toBeVisible();
    has = true;
    fireEvent(document, new Event('visibilitychange'));
    await settled();
    await GroupsSocket.last.signIn();
    GroupsSocket.last.roster(crew);
    await settled();
    expect(screen.queryByText(why)).toBeNull();
    expect(nav('Weekend crew').getByRole('button', { name: 'general' })).toBeVisible();
  });

  it('says so in place of settings that need groups', async () => {
    openApp('/settings/privacy');
    act(() => GroupsSocket.last.close());
    await settled();
    expect(screen.getByText(why)).toBeVisible();
    expect(screen.queryByText('Blocked people')).toBeNull();
  });

  it('leaves Home to friends and rooms', async () => {
    vi.spyOn(presenceStore, 'getSnapshot').mockReturnValue({ status: 'ready', selfCode: you, friends: [], requests: [] });
    openApp('/');
    act(() => GroupsSocket.last.close());
    await settled();
    expect(screen.queryByText(why)).toBeNull();
    expect(screen.queryByText('Direct messages')).toBeNull();
    expect(screen.getByRole('region', { name: 'Start something' })).toBeVisible();
  });
});

describe('Unread on Home', () => {
  it.each([WIDE, PHONE])('keeps mentions first and lets you read past the summary at %s', async size => {
    setMedia(size);
    const channels = Array.from({ length: 9 }, (_, index) => text('c' + index, 'chat-' + index, { unread: 1 }));
    channels.push(text('mentioned', 'plans', { mentions: 1, unread: 1 }));
    await open('/', [{ ...crew, channels }], { c8: [] });
    const list = () => within(screen.getByRole('region', { name: 'Unread' }));
    const more = () => list().getByRole('button', { name: 'Show 2 more conversations', expanded: false });
    expect(list().getAllByRole('button')[0]).toHaveAccessibleName('plans');
    expect(list().queryByRole('button', { name: 'chat-8' })).toBeNull();
    press(more());
    const fewer = list().getByRole('button', { name: 'Show fewer conversations', expanded: true });
    expect(fewer).toHaveFocus();
    expect(list().getByRole('button', { name: 'chat-8' })).toBeVisible();
    press(fewer);
    expect(more()).toHaveFocus();
    expect(list().queryByRole('button', { name: 'chat-8' })).toBeNull();
    press(more());
    press(list().getByRole('button', { name: 'chat-8' }));
    await calm();
    expect(writer('#chat-8')).toBeVisible();
  });
});

describe('A muted conversation', () => {
  const muted = { notificationMode: 'muted', unread: 12, mentions: 1 } as const;
  const said = 'Muted, 12 unread, 1 mention';
  const loud = () => document.querySelectorAll('.ui-badge, .ui-nav-row--unread, [data-unread]');

  it('counts beside its bell in every list, and toward nothing else', async () => {
    const quiet = { ...crew, channels: [text('t', 'general'), text('n', 'news', muted)] };
    await open('/', [quiet, direct(mara, 'active', { channels: [text('messages', 'messages', muted)], direct: { peer: mara, name: 'Mara', state: 'active' } })]);
    expect(nav('Home').getByRole('button', { name: 'Mara' })).toHaveAccessibleDescription(new RegExp(said + '$', 'u'));
    expect(nav('Home').getByText('12')).toBeVisible();
    expect(screen.queryByRole('region', { name: 'Unread' })).toBeNull();
    for (const name of ['Mara', 'news']) {
      search(name);
      expect(within(screen.getByRole('option', { name: new RegExp('^' + name, 'u') })).getByText(said)).toBeInTheDocument();
      expect(loud()).toHaveLength(0);
      fireEvent(screen.getByRole('dialog', { name: 'Search' }), new Event('cancel', { cancelable: true }));
    }
    press(nav('Main navigation').getByRole('button', { name: 'Weekend crew' }));
    await calm();
    expect(nav('Weekend crew').getByRole('button', { name: 'news' })).toHaveAccessibleDescription(said);
    expect(loud()).toHaveLength(0);
  });
});

it('lists direct messages by their last message, and does not move the one that you open', async () => {
  const chats = (...codes: string[]) => codes.map(code => direct(code, 'active', { direct: { peer: code, name: { [mara]: 'Mara', [dan]: 'Dan', [kim]: 'Kim' }[code]!, state: 'active' } }));
  const { socket } = await openAt('/', ...chats(mara, dan, kim), direct('clr-JJJJ-KKKK', 'incoming'));
  const names = () => nav('Home').getByRole('group', { name: 'Direct messages' });
  const order = () => within(names()).getAllByRole('button').map(row => row.textContent);
  expect(order()).toEqual(['clr-JJJJ-KKKK', 'Mara', 'Dan', 'Kim']);
  press(within(names()).getByRole('button', { name: 'Kim' }));
  await settled();
  expect(order()).toEqual(['clr-JJJJ-KKKK', 'Mara', 'Dan', 'Kim']);
  // Someone writes.
  socket.roster(...chats(dan, mara, kim), direct('clr-JJJJ-KKKK', 'incoming'));
  await settled();
  expect(order()).toEqual(['clr-JJJJ-KKKK', 'Dan', 'Mara', 'Kim']);
});

describe('A name from before others saw it', () => {
  const notice = () => screen.queryByText(/^Friends and people in your groups now see your name/)?.textContent;
  const mine = (names: Partial<typeof identity>) => vi.mocked(identityStore.getSnapshot).mockReturnValue({ ...identity, displayName: 'Jamie', nameExplained: false, ...names });

  it.each([['OK', '/'], ['Change name', '/settings/profile']])('is announced on Home until somebody presses %s', async (answer, path) => {
    mine({});
    const explain = vi.spyOn(identityStore, 'explainName').mockImplementation(() => { mine({ nameExplained: true }); });
    const { router, socket } = await openAt('/', crew);
    expect(notice()).toBe('Friends and people in your groups now see your name, Jamie.');
    await act(() => router.navigate('/friends'));
    expect(notice()).toBeUndefined();
    await act(() => router.navigate('/'));
    act(() => screen.getByText(answer).click());
    expect(explain).toHaveBeenCalledOnce();
    expect(router.state.location.pathname).toBe(path);
    await act(() => router.navigate('/'));
    socket.push(crew);
    expect(notice()).toBeUndefined();
  });

  it.each([
    ['somebody whose first run said it', { nameExplained: true }],
    ['somebody without a name', { displayName: '' }],
    ['somebody whose name nobody gets, because it is a friend code', { displayName: mara }],
  ])('is no news to %s', async (_, names) => {
    mine(names);
    await openAt('/', crew);
    expect(notice()).toBeUndefined();
  });

  it('says the name the way others see it', async () => {
    mine({ displayName: ' Jamie \u202e ' + 'S'.repeat(60) });
    await openAt('/', crew);
    expect(notice()).toBe('Friends and people in your groups now see your name, Jamie ' + 'S'.repeat(34) + '.');
  });
});

describe('An open room of a friend', () => {
  const friend = (code: string, open = true) => ({ code, online: true, lastSeenSecondsAgo: null,
    hosting: open ? { roomId: code, viewerUrl: window.location.origin + '/r/room?access=public#key', viewerCount: 1, sharingState: 'live' as const } : null });
  const friends = (...list: ReturnType<typeof friend>[]) => {
    vi.spyOn(presenceStore, 'getSnapshot').mockReturnValue({ status: 'ready', selfCode: you, requests: [], friends: list });
  };
  beforeEach(() => {
    vi.spyOn(contactsStore, 'getSnapshot').mockReturnValue({ contacts: [{ code: mara, name: 'Mara', addedAt: 1, confirmed: true }, { code: dan, name: 'Dan', addedAt: 1, confirmed: true }] });
  });

  it.each([['tile', WIDE], ['tab', PHONE]])('is marked on the %s of Home, from everywhere that does not show it', async (kind, size) => {
    setMedia(size);
    friends(friend(mara), friend(dan, false));
    const { router, socket } = await openAt('/settings', crew);
    const home = () => nav(kind === 'tab' ? 'Tabs' : 'Main navigation').getByRole('link', { name: /Home/ });
    const mark = () => document.querySelectorAll('.ui-badge--room').length;
    expect(home()).toHaveAccessibleName('Home, Mara has a room open');
    expect(mark()).toBe(1);
    // It is no message.
    expect(document.querySelector('[data-unread]')).toBeNull();
    for (const path of ['/', '/friends']) {
      await act(() => router.navigate(path));
      expect(home()).toHaveAccessibleName('Home');
      expect(mark()).toBe(0);
    }
    await act(() => router.navigate('/groups'));
    expect(mark()).toBe(1);
    friends(friend(mara), friend(dan));
    socket.push(crew, direct(kim, 'incoming'));
    // What waits for you is more important, so its number stands there now.
    expect(home()).toHaveAccessibleName(/Home, 2 friends have a room open$/);
    expect(mark()).toBe(0);
    expect(home().parentElement).toHaveTextContent('1 waiting');
    friends(friend(mara, false), friend(dan, false));
    socket.push(crew);
    expect(home()).toHaveAccessibleName('Home');
    expect(mark()).toBe(0);
  });
});

describe('A room of yours that you left', () => {
  const happening = () => screen.queryByRole('region', { name: 'Happening now' });
  const wait = (ms: number) => act(() => { vi.advanceTimersByTime(ms); });

  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(presenceStore, 'getSnapshot').mockReturnValue({ status: 'ready', selfCode: you, friends: [], requests: [] });
    leftRooms.enter('room', Date.now() + 3_600_000);
    leftRooms.leave('room', Date.now() + 60_000);
  });
  afterEach(() => {
    act(() => leftRooms.forget('room'));
    vi.useRealTimers();
  });

  it('is on Home with the way back, until its time is over', async () => {
    await openAt('/', crew);
    const row = within(happening()!);
    expect(row.getByText('Your room is still open')).toBeVisible();
    expect(row.getByText('It closes in 60 seconds without you.')).toBeVisible();
    expect(row.getByRole('link', { name: 'Go back to your room' })).toHaveAttribute('href', '/present/room');
    expect(screen.queryByText(/^It’s quiet right now/)).toBeNull();
    wait(12_000);
    expect(row.getByText('It closes in 48 seconds without you.')).toBeVisible();
    wait(47_000);
    expect(row.getByText('It closes in 1 second without you.')).toBeVisible();
    wait(1_000);
    expect(happening()).toBeNull();
    expect(screen.getByText(/^It’s quiet right now/)).toBeVisible();
  });

  it('is gone from Home once you close it, and the keyboard stays on the page', async () => {
    await openAt('/', crew);
    press(within(happening()!).getByRole('button', { name: 'Close room' }));
    expect(happening()).toBeNull();
    await settled();
    wait(50);
    expect(screen.getByRole('heading', { level: 1 })).toHaveFocus();
  });

  it.each([['tile', WIDE], ['tab', PHONE]])('is marked on the %s of Home, from everywhere else', async (kind, size) => {
    setMedia(size);
    const { router } = await openAt('/friends', crew);
    const home = () => nav(kind === 'tab' ? 'Tabs' : 'Main navigation').getByRole('link', { name: /Home/ });
    expect(home()).toHaveAccessibleName('Home, your room is still open');
    expect(document.querySelectorAll('.ui-badge--room')).toHaveLength(1);
    await act(() => router.navigate('/'));
    expect(home()).toHaveAccessibleName('Home');
    await act(() => router.navigate('/settings'));
    expect(home()).toHaveAccessibleName('Home, your room is still open');
    wait(60_000);
    expect(home()).toHaveAccessibleName('Home');
    expect(document.querySelector('.ui-badge--room')).toBeNull();
  });
});

describe('People who wait for an answer', () => {
  const requests = () => within(screen.getByRole('region', { name: 'Waiting for you' }));

  it('come first on Home, and an accepted one opens the conversation', async () => {
    const { socket } = await openAt('/', direct(mara, 'incoming'), direct(dan, 'incoming'), crew);
    expect(screen.queryByText(/^It’s quiet right now/)).toBeNull();
    expect(within(screen.getByRole('main')).getAllByRole('region')[1]).toHaveAccessibleName('Waiting for you');
    expect(requests().getByText('From Weekend crew')).toBeVisible();
    // A shared name proves nothing, so the code is there to compare.
    expect(requests().getByText(mara)).toBeVisible();
    press(requests().getByRole('button', { name: 'Accept messages from Mara' }));
    expect(socket.request.command).toEqual({ type: 'acceptDirect', id: 'dm-' + mara });
    expect(requests().getByRole('button', { name: 'Decline messages from Mara' })).toBeDisabled();
    socket.refuse('unavailable');
    expect(await requests().findByRole('alert')).toHaveTextContent(/The server is busy/);
    press(requests().getByRole('button', { name: 'Accept messages from Mara' }));
    expect(requests().queryByRole('alert')).toBeNull();
    socket.roster(direct(mara, 'active'), direct(dan, 'incoming'), crew);
    await settled();
    expect(heading()).toBe('Mara');
    expect(writer('Mara')).toHaveFocus();
  });

  it('are gone from Home once they are declined, and you stay there', async () => {
    vi.spyOn(presenceStore, 'getSnapshot').mockReturnValue({ status: 'ready', selfCode: you, friends: [], requests: [] });
    const { socket } = await openAt('/', direct(mara, 'incoming'), crew);
    press(requests().getByRole('button', { name: 'Decline messages from Mara' }));
    expect(socket.request.command).toEqual({ type: 'dismissDirect', id: 'dm-' + mara });
    socket.roster(crew);
    await settled();
    expect(screen.queryByRole('region', { name: 'Waiting for you' })).toBeNull();
    expect(screen.getByText(/^It’s quiet right now/)).toBeVisible();
    expect(heading()).toBe('Home');
  });

  it('may want to be friends', async () => {
    vi.spyOn(presenceStore, 'getSnapshot').mockReturnValue({ status: 'ready', selfCode: you, friends: [], requests: [mara, dan] });
    vi.spyOn(contactsStore, 'add').mockReturnValue({ code: mara, name: '', confirmed: false, addedAt: 0 });
    await open('/', [crew]);
    press(requests().getByRole('button', { name: 'Accept Mara' }));
    expect(contactsStore.add).toHaveBeenCalledWith(mara, '', identity.friendCode);
    expect(requests().getByText('Somebody wants to be friends')).toBeVisible();
    press(requests().getByRole('button', { name: 'Ignore ' + dan }));
    expect(requests().queryByText(dan)).toBeNull();
  });

  it('say who they are, and keep that name once you accept', async () => {
    vi.spyOn(presenceStore, 'getSnapshot').mockReturnValue({ status: 'ready', selfCode: you, friends: [], requests: [kim], names: [{ code: kim, name: 'Kim' }] });
    onTestFinished(() => contactsStore.remove(kim));
    await open('/', [crew]);
    // Anyone can choose a name, so the code stays beside it.
    expect(requests().getByText('Kim wants to be friends')).toBeVisible();
    expect(requests().getByText(kim)).toBeVisible();
    press(requests().getByRole('button', { name: 'Accept Kim' }));
    expect(contactsStore.getSnapshot().contacts).toMatchObject([{ code: kim, name: '', sharedName: 'Kim' }]);
    // You share no group, so there is nothing to open yet.
    expect(nav('Home').getByRole('link', { name: 'Kim' })).toBeVisible();
  });
});

describe('A connection that is lost', () => {
  const lost = 'Can’t reach the server. Trying again…';
  const wait = (ms: number) => act(() => { vi.advanceTimersByTime(ms); });
  const lounge = { ...crew, voiceEnabled: true, channels: [text('t', 'general', { unread: 2 }), voice('v', 'Lounge')],
    members: [member(you), member(mara, { name: 'Mara' }), member(dan, { name: 'Dan', online: true, voiceChannelId: 'v' })] };
  const hosting = { roomId: 'room', viewerUrl: window.location.origin + '/r/room?access=public#key', viewerCount: 1, sharingState: 'live' as const };
  const friend = () => nav('Home').getByRole('button', { name: 'Mara' });

  beforeEach(() => {
    vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(new Response())));
    vi.spyOn(contactsStore, 'getSnapshot').mockReturnValue({ contacts: [{ code: mara, name: 'Mara', addedAt: 1, confirmed: true }] });
    vi.spyOn(presenceStore, 'getSnapshot').mockReturnValue({ status: 'ready', selfCode: you, requests: [], friends: [{ code: mara, online: true, lastSeenSecondsAgo: null, hosting }] });
  });
  afterEach(() => { vi.useRealTimers(); });

  async function lose() {
    const { socket } = await openAt('/', lounge);
    vi.useFakeTimers();
    vi.mocked(presenceStore.getSnapshot).mockReturnValue({ status: 'reconnecting', selfCode: you, friends: [], requests: [] });
    act(() => socket.close());
  }
  const now = () => screen.queryByRole('region', { name: 'Happening now' })?.textContent;

  it('changes nothing on screen while it is back at once', async () => {
    await lose();
    const before = now();
    expect(before).toMatch(/Mara’s room.*Dan is in Lounge/);
    wait(1_400);
    expect(now()).toBe(before);
    search('lounge');
    expect(options()).toEqual(['Join Lounge, Weekend crew, 1 here']);
    fireEvent.keyDown(document.activeElement!, { key: 'k', ctrlKey: true });
    expect(friend()).toHaveAccessibleDescription(/Online/);
    expect(screen.queryByText(lost)).toBeNull();
  });

  it('is said after a moment, and then nothing claims to happen now', async () => {
    await lose();
    wait(1_600);
    expect(screen.getByText(lost)).toBeVisible();
    expect(now()).toBeUndefined();
    expect(friend()).not.toHaveAccessibleDescription(/Online|Offline/);
    expect(screen.getByText('You’ll see who is online once you’re connected.')).toBeVisible();
    // What you have not read is still the same, and nobody knows that it is quiet.
    expect(within(screen.getByRole('region', { name: 'Unread' })).getByRole('button', { name: 'general' })).toBeVisible();
    expect(screen.queryByText(/^It’s quiet right now/)).toBeNull();
    // Nor who is in a call, wherever someone looks.
    search('lounge');
    expect(options()).toEqual(['Join Lounge, Weekend crew']);
    fireEvent.keyDown(document.activeElement!, { key: 'k', ctrlKey: true });
    press(nav('Main navigation').getByRole('button', { name: 'Weekend crew' }));
    expect(nav('Weekend crew').getByRole('button', { name: 'Lounge' })).toBeVisible();
    expect(nav('Weekend crew').queryByText('Dan')).toBeNull();
    press(nav('Main navigation').getByRole('link', { name: 'Home' }));
    // A page that opens later knows no more than the one before.
    press(nav('Home').getByRole('link', { name: 'Friends' }));
    const friends = within(screen.getByRole('region', { name: 'Your friends' }));
    expect(friends.getByRole('heading')).toHaveTextContent('All friends, 1');
    expect(friends.getByRole('button', { name: 'Mara' })).toHaveAccessibleDescription(new RegExp('^\\s*' + mara + '\\s*$'));
  });

  it('says nothing about you and your friends while the page still opens, or beside someone a group shows', async () => {
    vi.useFakeTimers();
    vi.mocked(presenceStore.getSnapshot).mockReturnValue({ status: 'connecting', selfCode: null, friends: [], requests: [] });
    const { socket } = await openAt('/', lounge);
    const note = () => screen.queryByText('You’ll see who is online once you’re connected.');
    const own = within(screen.getByRole('group', { name: 'You' }));
    expect(friend()).not.toHaveAccessibleDescription(/Online|Offline/);
    expect(own.queryByText(/^(?:Online|Offline)$/)).toBeNull();
    expect(note()).toBeNull();
    wait(1_600);
    expect(own.getByText('Offline')).toBeInTheDocument();
    expect(note()).toBeVisible();
    socket.push({ ...lounge, members: [member(you), member(mara, { name: 'Mara', online: true })] });
    expect(friend()).toHaveAccessibleDescription(/Online/);
    expect(note()).toBeNull();
  });

  it.each([['/', WIDE], ['/groups', WIDE], ['/', PHONE], ['/groups', PHONE]])('is said on %s too when there never was one (%s)', (path, size) => {
    setMedia(size);
    vi.useFakeTimers();
    vi.mocked(presenceStore.getSnapshot).mockReturnValue({ status: 'connecting', selfCode: null, friends: [], requests: [] });
    openApp(path);
    act(() => GroupsSocket.last.close());
    expect(screen.queryByText(lost)).toBeNull();
    expect(screen.queryByText(/^It’s quiet right now/)).toBeNull();
    wait(1_600);
    expect(screen.getAllByText(lost)).toHaveLength(1);
  });
});

describe('Search', () => {
  it.each(['/', '/friends', '/groups', '/settings/privacy'])('can skip the sidebar or search without leaving %s', async path => {
    await open(path, [crew], { t: [] });
    press(button('Skip to content'));
    expect(screen.getByRole('main')).toHaveFocus();
    const trigger = button('Search');
    expect(trigger).toHaveAttribute('aria-keyshortcuts', 'Control+K');
    trigger.focus();
    press(trigger);
    expect(screen.getByRole('combobox', { name: 'Search' })).toHaveFocus();
    press(within(screen.getByRole('dialog')).getByRole('button', { name: 'Cancel' }));
    expect(trigger).toHaveFocus();
    expect(window.location.pathname).toBe(path);
  });

  it('clears a query or a rejected link and returns to search without a keyboard', async () => {
    setMedia(PHONE, TOUCH);
    await open('/', [crew]);
    press(button('Search'));
    const field = screen.getByRole('combobox', { name: 'Search' });
    fireEvent.change(field, { target: { value: 'not a match' } });
    expect(field).toHaveAccessibleDescription(/Nothing matches/);
    press(button('Clear search'));
    expect(field).toHaveValue('');
    expect(field).toHaveFocus();
    press(screen.getByRole('option', { name: 'Join with a link or code' }));
    const link = screen.getByRole('combobox', { name: 'Link or code' });
    fireEvent.change(link, { target: { value: 'bad link' } });
    fireEvent.keyDown(link, { key: 'Enter' });
    expect(link).toBeInvalid();
    press(button('Clear link or code'));
    expect(link).toBeValid();
    expect(link).toHaveValue('');
    expect(link).toHaveFocus();
    press(button('Back to search'));
    expect(screen.getByRole('combobox', { name: 'Search' })).toHaveFocus();
    press(button('Cancel'));
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it.each(['/', '/friends', '/groups', '/settings/about', '/settings/privacy'])('opens a conversation picked on %s', async path => {
    await open(path, [crew, books], { t: [], n: [message('1', { body: 'Fresh' })], u: [] });
    fireEvent.keyDown(search('new'), { key: 'Enter' });
    await calm();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(window.location.pathname).toBe('/groups');
    expect(heading()).toBe('news');
    expect(article('Fresh')).toBeVisible();
    expect(writer('#news')).toHaveFocus();
    expect(GroupsSocket.all).toHaveLength(1);
  });

  it('keeps the chosen result while others move, and opens that one', async () => {
    const { server } = await open('/', [crew, books], { t: [], u: [] });
    const field = search('general');
    expect(options()).toEqual(['general, Weekend crew', 'general, Book club']);
    fireEvent.keyDown(field, { key: 'ArrowDown' });
    expect(chosen()).toBe('general, Book club');
    // Something new moves the other group's channel below this one, and more.
    server.groups = [{ ...crew, channels: [text('x', 'general talk'), ...crew.channels] }, { ...books, channels: [text('u', 'general', { unread: 2 })] }];
    GroupsSocket.last.push(...server.groups);
    expect(options()[0]).toBe('general, Book club, 2 unread');
    expect(chosen()).toBe('general, Book club, 2 unread');
    fireEvent.keyDown(field, { key: 'Enter' });
    await calm();
    expect(screen.getByRole('navigation', { name: 'Book club' })).toBeVisible();
  });

  it('opens with where you were and what is new, without a word typed', async () => {
    await open('/groups', [crew, { ...books, channels: [text('u', 'general', { unread: 2 })] }], { t: [], n: [], u: [] });
    press(button('news'));
    await calm();
    const field = search('');
    const part = (name: string) => within(screen.getByRole('group', { name })).getAllByRole('option').map(said);
    expect(part('Recent')).toEqual(['general, Weekend crew']);
    expect(part('Unread')).toEqual(['general, Book club, 2 unread']);
    expect(part('Actions')).toContain('Create a room');
    // Enter alone goes back to the last place.
    fireEvent.keyDown(field, { key: 'Enter' });
    await calm();
    expect(writer()).toHaveFocus();
  });

  it('puts the cursor into the message box also when its conversation is already open', async () => {
    await open('/groups', [crew], { t: [] });
    button('Members').focus();
    fireEvent.keyDown(search('general'), { key: 'Enter' });
    await calm();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(writer()).toHaveFocus();
    // On a touch screen that would open the keyboard.
    setMedia(TOUCH);
    button('Members').focus();
    fireEvent.keyDown(search('general'), { key: 'Enter' });
    await calm();
    expect(button('Members')).toHaveFocus();
  });

  it('gives the focus back when it closes without a choice', async () => {
    await open('/groups', [crew], { t: [] });
    button('Members').focus();
    search('gen');
    fireEvent(screen.getByRole('dialog'), new Event('cancel', { cancelable: true }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(button('Members')).toHaveFocus();
  });

  it('asks a friend for a direct message, and shows the request', async () => {
    vi.spyOn(contactsStore, 'getSnapshot').mockReturnValue({ contacts: [{ code: mara, name: 'Mara K', addedAt: 1, confirmed: true }] });
    const { socket } = await openAt('/', crew);
    fireEvent.keyDown(search('mara'), { key: 'Enter' });
    expect(socket.request.command).toEqual({ type: 'requestDirect', groupId: 'g', code: mara });
    socket.roster(crew, direct(mara, 'outgoing'));
    await calm();
    expect(window.location.pathname).toBe('/groups');
    expect(heading()).toBe('Mara K');
  });

  it('says when a friend could not be asked, although it is closed by then', async () => {
    vi.spyOn(contactsStore, 'getSnapshot').mockReturnValue({ contacts: [{ code: mara, name: 'Mara K', addedAt: 1, confirmed: true }] });
    const { socket } = await openAt('/', crew);
    fireEvent.keyDown(search('mara'), { key: 'Enter' });
    socket.refuse('unavailable');
    await calm();
    expect(screen.getByRole('alert')).toHaveTextContent(/^Your last change didn’t go through/);
    expect(heading()).toBe('Home');
  });

  it('takes a friend code and fills it in', async () => {
    await open('/', [crew]);
    const field = search(dan);
    expect(field).toHaveAttribute('type', 'text');
    expect(options()).toEqual(['Add ' + dan + ', Friend code']);
    fireEvent.keyDown(field, { key: 'Enter' });
    const dialog = within(screen.getByRole('dialog', { name: 'Add a friend' }));
    expect(dialog.getByRole('textbox', { name: 'Friend code' })).toHaveValue(dan);
    expect(dialog.getByRole('textbox', { name: 'Nickname' })).toHaveFocus();
  });

  it('says why a pasted link leads nowhere, and keeps it off the screen', async () => {
    await open('/', [crew]);
    const field = search(window.location.origin + '/r/room?access=public');
    expect(field).toHaveAttribute('type', 'password');
    expect(screen.queryAllByRole('option')).toEqual([]);
    expect(screen.getByRole('alert')).toHaveTextContent('This link doesn’t work hereSome of it may be missing. Copy the whole link.');
    fireEvent.keyDown(field, { key: 'Enter' });
    expect(window.location.pathname).toBe('/');
  });

  it('leaves the Enter that ends a composition to the input method', async () => {
    await open('/', [crew]);
    const field = search('news');
    fireEvent.keyDown(field, { key: 'Enter', keyCode: 229 });
    expect(screen.getByRole('dialog', { name: 'Search' })).toBeVisible();
    expect(window.location.pathname).toBe('/');
  });
});

describe('A pasted invitation', () => {
  const review = () => within(screen.getByRole('region', { name: 'Invitation' }));
  const enter = async (field: HTMLElement) => {
    fireEvent.keyDown(field, { key: 'Enter' });
    await calm();
  };
  beforeEach(() => { stubInvitation({ id: 'offered', group: 'Book club', members: 5, full: false, from: 'Mara' }); });

  it.each(['/', '/friends', '/groups', '/settings/about'])('says where it leads before anything is sent, from %s', async path => {
    await open(path, [crew], { t: [], n: [] });
    if (path === '/groups') write('Half a thought');
    const field = search(window.location.origin + '/join#' + invitation);
    expect(field).toHaveAttribute('type', 'password');
    expect(options()).toEqual(['Review this invitation, Group']);
    const before = GroupsSocket.last.sent.length;
    await enter(field);
    expect(heading()).toBe('Invitation');
    const offered = await review().findByRole('heading', { level: 2 });
    expect(offered).toHaveTextContent('Mara invited you to Book club');
    // The title has the keyboard, so a second Enter does not join by accident.
    expect(offered).toHaveFocus();
    expect(button('Join group')).toBeEnabled();
    // It is only sent once you say so, and it stays out of the history.
    expect(GroupsSocket.last.commands.slice(before).some(command => command.type === 'redeem')).toBe(false);
    expect(JSON.stringify([window.location.href, window.history.state, { ...localStorage }, { ...sessionStorage }])).not.toContain(invitation);
    if (path !== '/groups') return;
    await travel(() => press(button('Not now')));
    await calm();
    expect(writer()).toHaveValue('Half a thought');
  });

  it('gives way to another one that is pasted while it is there', async () => {
    await open('/groups', [crew], { t: [] });
    await enter(search(invitation));
    await review().findByRole('button', { name: 'Join group' });
    stubInvitation({ id: 'offered', group: 'Climbing', members: 1, full: false });
    await enter(search(invitation.replaceAll('a', 'b')));
    expect(await review().findByText('Climbing')).toBeVisible();
    expect(review().getByRole('heading', { level: 2 })).toHaveTextContent('You’re invited to Climbing');
    expect(review().getByText('1 member')).toBeVisible();
  });

  it('opens nowhere else than where it belongs', async () => {
    const opened = vi.spyOn(window, 'open').mockReturnValue(null);
    await open('/', [crew]);
    const link = 'https://friends.example/join#' + invitation;
    const field = search(link);
    expect(options()).toEqual(['Open this invitation, On friends.example']);
    await enter(field);
    expect(opened).toHaveBeenCalledWith(link, '_blank', 'noopener');
    expect(heading()).toBe('Home');
  });

  it('is as good as the code of another device where a link is asked for', async () => {
    await open('/', [crew]);
    press(button('Join with a link or code'));
    const field = screen.getByRole('combobox', { name: 'Link or code' });
    // Whoever reads ten letters off another screen has to see what they type.
    fireEvent.change(field, { target: { value: 'k7qm4 rtx9p' } });
    expect(field).toHaveAttribute('type', 'text');
    expect(options()).toEqual(['Link this browser, Device code']);
    fireEvent.change(field, { target: { value: invitation } });
    expect(field).toHaveAttribute('type', 'password');
    expect(options()).toEqual(['Review this invitation, Group']);
    fireEvent.change(field, { target: { value: 'k7qm4 rtx9p' } });
    await enter(field);
    expect(window.location.pathname).toBe('/link');
    expect(screen.getByRole('heading', { name: 'Use your groups on this browser?' })).toBeVisible();
  });
});

describe('On a phone', () => {
  beforeEach(() => setMedia(PHONE));
  const talk = Array.from({ length: 10 }, (_, index) => message('m' + index));

  it('keeps the reading position through the list of channels, the only way to change them', async () => {
    layMessages();
    const { server } = await open('/groups', [crew], { t: talk, n: [message('n1')] });
    expect(nav('Weekend crew').getByRole('button', { name: 'general' })).toBeVisible();
    expect(screen.getByRole('main', { hidden: true })).not.toBeVisible();
    press(button('general'));
    await calm();
    const first = historyList();
    expect(first.scrollTop).toBe(700);
    first.scrollTop = 350;
    fireEvent.scroll(first);
    expect(button('Jump to latest')).toBeVisible();
    await travel();
    expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
    press(button('news'));
    await calm();
    expect(heading()).toBe('news');
    await travel();
    // More arrives in the meantime, and the same message stays in place.
    server.pages = { ...server.pages, t: [...talk, message('m10'), message('m11')] };
    press(button('general'));
    await calm();
    expect(historyList()).not.toBe(first);
    expect(historyList().scrollTop).toBe(350);
    press(button('Jump to latest'));
    expect(historyList().scrollTop).toBe(900);
  });

  it('goes back one level at a time, and forward again', async () => {
    const { router } = await open('/', [crew], { t: [], n: [] });
    expect(heading()).toBe('Home');
    press(nav('Tabs').getByRole('button', { name: 'Groups' }));
    await calm();
    expect(nav('Weekend crew').getByRole('button', { name: 'news' })).toBeVisible();
    expect(screen.getByRole('navigation', { name: 'Tabs' })).toBeVisible();
    press(button('news'));
    await calm();
    expect(heading()).toBe('news');
    // The conversation has the whole screen.
    expect(screen.queryByRole('navigation', { name: 'Tabs' })).toBeNull();
    expect(screen.queryByRole('navigation', { name: 'Weekend crew' })).toBeNull();
    await travel(() => press(button('Back')));
    expect(screen.getByRole('navigation', { name: 'Weekend crew' })).toBeVisible();
    await travel(() => window.history.forward());
    await calm();
    expect(heading()).toBe('news');
    await travel();
    await travel();
    expect(router.state.location.pathname).toBe('/');
    expect(heading()).toBe('Home');
  });

  it('puts the list of channels between Home and a group joined with a code', async () => {
    const { server } = await open('/', [], { u: [] });
    stubInvitation({ id: 'offered', group: 'Book club', members: 2, full: false, from: 'Mara' });
    fireEvent.keyDown(search(invitation), { key: 'Enter' });
    server.groups = [books];
    press(await screen.findByRole('button', { name: 'Join group' }));
    await calm();
    expect(heading()).toBe('general');
    await travel();
    expect(screen.getByRole('navigation', { name: 'Book club' })).toBeVisible();
    await travel();
    expect(window.location.pathname).toBe('/');
  });

  it('goes back to the list in a window that was wide a moment ago', async () => {
    setMedia(WIDE);
    await open('/groups', [crew], { t: [], n: [] });
    press(button('news'));
    await calm();
    press(button('general'));
    await calm();
    act(() => setMedia(PHONE));
    expect(screen.queryByRole('navigation', { name: 'Weekend crew' })).toBeNull();
    press(button('Back'));
    await calm();
    expect(screen.getByRole('navigation', { name: 'Weekend crew' })).toBeVisible();
    expect(screen.queryByRole('heading', { level: 1 })).toBeNull();
    // From here on it is a phone like any other.
    press(button('news'));
    await calm();
    await travel(() => press(button('Back')));
    expect(screen.getByRole('navigation', { name: 'Weekend crew' })).toBeVisible();
  });

  it('shows the groups at the side only on their own tab', async () => {
    const { router } = await open('/', [crew], { t: [] });
    const rail = () => screen.queryByRole('navigation', { name: 'Main navigation' });
    const tabs = () => screen.queryByRole('navigation', { name: 'Tabs' });
    for (const path of ['/', '/friends', '/settings']) {
      act(() => { void router.navigate(path); });
      await calm();
      expect(tabs()).toBeVisible();
      expect(rail()).toBeNull();
    }
    press(nav('Tabs').getByRole('button', { name: 'Groups' }));
    await calm();
    expect(within(rail()!).getByRole('button', { name: 'Weekend crew' })).toBeVisible();
    // Home is a tab already.
    expect(within(rail()!).queryByRole('link', { name: 'Home' })).toBeNull();
    press(button('general'));
    await calm();
    expect(rail()).toBeNull();
    expect(tabs()).toBeNull();
  });

  it('keeps the tabs where the first group is added', async () => {
    await open('/', []);
    press(nav('Tabs').getByRole('button', { name: 'Groups' }));
    await calm();
    expect(heading()).toBe('Add a group');
    expect(nav('Tabs').getByRole('link', { name: 'Home' })).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Back' })).toBeNull();
  });

  it('goes back from a direct message to Home, where they are listed, also without a page before it', async () => {
    setMedia(WIDE);
    await open('/', [crew, direct(mara, 'active')], { messages: [] });
    press(nav('Home').getByRole('button', { name: 'Mara' }));
    await calm();
    act(() => setMedia(PHONE));
    press(button('Back'));
    await calm();
    expect(heading()).toBe('Home');
    expect(nav('Tabs').getByRole('link', { name: 'Home' })).toHaveAttribute('aria-current', 'page');
  });

  it('names everyone who writes to you once on Home, which has no list beside it', async () => {
    const eve = 'clr-GGGG-HHHH';
    const lines = text('messages', 'messages', { unread: 2 });
    await open('/', [crew, direct(mara, 'incoming'), direct(dan, 'active', { channels: [lines] }), direct(eve, 'active')]);
    const rows = (title: string) => within(screen.getByRole('region', { name: title })).getAllByRole('button').map(row => row.textContent);
    expect(rows('Waiting for you')).toEqual(['Mara wants to message you', 'Decline', 'Accept']);
    expect(rows('Unread')).toEqual([dan]);
    expect(rows('Direct messages')).toEqual([eve]);
  });

  it('offers a first direct message on Home once a friend can get one', async () => {
    const { server } = await open('/', [crew]);
    const offer = () => within(screen.getByRole('region', { name: 'Start something' })).queryByRole('button', { name: 'Message a friend' });
    expect(offer()).toBeNull();
    act(() => { contactsStore.add(mara, 'Mara', you); });
    press(offer()!);
    await calm();
    expect(heading()).toBe('Friends');
    server.groups = [crew, direct(mara, 'active')];
    GroupsSocket.last.push(...server.groups);
    press(nav('Tabs').getByRole('link', { name: 'Home' }));
    await calm();
    expect(offer()).toBeNull();
    act(() => { contactsStore.remove(mara); });
  });

  it('opens a direct message from Home and returns there', async () => {
    await open('/', [crew, direct(mara, 'active')], { messages: [message('1', { body: 'Psst' })] });
    press(within(screen.getByRole('main')).getByRole('button', { name: 'Mara' }));
    await calm();
    expect(article('Psst')).toBeVisible();
    await travel(() => press(button('Back')));
    expect(heading()).toBe('Home');
  });
});
