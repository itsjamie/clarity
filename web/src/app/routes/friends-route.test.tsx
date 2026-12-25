import { act, fireEvent, screen, within } from '@testing-library/react';
import { dan, group, identity, mara, member, stubServer, text, voice, you } from '@/testing/groups-server';
import { openAt, pick } from '@/testing/app';
import { press } from '@/testing/press';
import { contactsStore, presenceStore } from '@/lib/presence/presence-service';
import type { FriendPresence } from '@/generated/protocol';

const [kim, lea] = ['clr-GGGG-HHHH', 'clr-JJJJ-KKKK'];
const crew = group({ voiceEnabled: true, channels: [text('t', 'general'), voice('v', 'Lounge')],
  members: [member(you, { role: 'owner' }), member(mara, { name: 'Mara' }), member(kim), member(lea)] });
const contact = (code: string, name: string, more = {}) => ({ code, name, addedAt: 1, confirmed: true, ...more });
const seen = (code: string, more: Partial<FriendPresence> = {}): FriendPresence => ({ code, online: false, lastSeenSecondsAgo: null, hosting: null, ...more });

function know(contacts: ReturnType<typeof contact>[], friends?: FriendPresence[], requests: string[] = []) {
  vi.spyOn(contactsStore, 'getSnapshot').mockReturnValue({ contacts });
  vi.spyOn(presenceStore, 'getSnapshot').mockReturnValue(friends ? { status: 'ready', selfCode: you, friends, requests } : { status: 'connecting', selfCode: null, friends: [], requests: [] });
}
const friends = () => within(screen.getByRole('region', { name: 'Your friends' }));
const row = (name: string, area = friends()) => area.getByRole('button', { name });
const sidebar = () => within(screen.getByRole('navigation', { name: 'Home' }));
/** All that a row says beside the name, once. */
const only = (words: string) => new RegExp('^\\s*' + words + '\\s*$', 'u');

beforeEach(stubServer);
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('Friends', () => {
  const everyone = [contact(mara, ''), contact(kim, 'Kim'), contact(lea, 'Lea')];

  it('start with who can be reached, and say it once', async () => {
    know(everyone, [seen(mara, { online: true }), seen(kim, { lastSeenSecondsAgo: 20 }), seen(lea, { lastSeenSecondsAgo: 7_300 })]);
    await openAt('/friends', crew);
    expect(friends().getAllByRole('region').map(item => within(item).getByRole('heading').textContent)).toEqual(['Online, 1', 'Offline, 2']);
    expect(row('Mara')).toHaveAccessibleDescription(only('Online'));
    expect(row('Kim')).toHaveAccessibleDescription(only('Last seen just now'));
    expect(row('Lea')).toHaveAccessibleDescription(only('Last seen 2h ago'));
    // The sidebar has less room, and tells a screen reader the same.
    expect(row('Mara', sidebar())).toHaveAccessibleDescription(only('Online'));
    expect(sidebar().getByText('just now')).toBeVisible();
    expect(row('Kim', sidebar())).toHaveAccessibleDescription(only('Last seen just now'));
  });

  it('are online while a group sees them, whatever the presence service says', async () => {
    know(everyone, [seen(mara), seen(kim), seen(lea)]);
    await openAt('/friends', { ...crew, members: [member(you), member(mara, { name: 'Mara', online: true, voiceChannelId: 'v' })] });
    expect(within(screen.getByRole('region', { name: 'Online' })).getByRole('button', { name: 'Mara' })).toHaveAccessibleDescription(only('In Lounge, Weekend crew'));
    expect(row('Mara', sidebar())).toHaveAccessibleDescription(only('Online'));
  });

  it('are one list while nobody’s presence is known', async () => {
    know(everyone);
    await openAt('/friends', crew);
    expect(friends().getByRole('heading')).toHaveTextContent('All friends, 3');
    expect(friends().queryByText(/Offline|Last seen/)).toBeNull();
  });

  it('are not called offline before the server said anything about them', async () => {
    vi.useFakeTimers();
    onTestFinished(() => { vi.useRealTimers(); });
    know([...everyone, contact(dan, '')], []);
    await openAt('/friends', crew);
    expect(friends().getByRole('heading')).toHaveTextContent('All friends, 4');
    // Nobody ever gave Dan a name. His code stands there once.
    expect(friends().getAllByText(dan)).toHaveLength(1);
    // It had the time to answer, so none of them kept you.
    act(() => { vi.advanceTimersByTime(1_600); });
    expect(friends().getByRole('heading')).toHaveTextContent('Offline, 4');
  });

  it('keep a menu or a question open while they come and go, and what you typed in it', async () => {
    vi.useFakeTimers();
    onTestFinished(() => { vi.useRealTimers(); });
    know(everyone, [seen(mara, { online: true }), seen(kim), seen(lea)]);
    const { socket } = await openAt('/friends', crew);
    const parts = () => friends().getAllByRole('region').map(item => within(item).getAllByRole('heading')[0]!.textContent);
    const options = friends().getByRole('button', { name: 'Options for Mara' });
    const now = (friends?: FriendPresence[]) => {
      know(everyone, friends);
      // Anything the server says draws the page again.
      act(() => socket.push(crew));
      act(() => { vi.advanceTimersByTime(1_600); });
    };
    press(options);
    now([seen(mara), seen(kim), seen(lea)]);
    expect(parts()).toEqual(['Online, 1', 'Offline, 2']);
    press(screen.getByRole('menuitem', { name: 'Rename' }));
    const field = screen.getByRole('textbox', { name: 'Nickname' });
    fireEvent.change(field, { target: { value: 'Mars' } });
    now();
    expect(parts()).toEqual(['All friends, 3']);
    now([seen(mara), seen(kim, { online: true }), seen(lea)]);
    expect(field).toBeVisible();
    expect(field).toHaveValue('Mars');
    press(screen.getByRole('button', { name: 'Cancel' }));
    expect(options).toHaveFocus();
    act(() => options.blur());
    expect(parts()).toEqual(['Online, 1', 'Offline, 2']);
    // Someone who is not here stays as well when nobody's presence is known anymore.
    press(friends().getByRole('button', { name: 'Options for Lea' }));
    const menu = screen.getByRole('menu');
    now();
    expect(parts()).toEqual(['All friends, 3']);
    expect(menu).toBeVisible();
  });

  it('offer their open room before anything else', async () => {
    const hosting = { roomId: 'room', viewerUrl: window.location.origin + '/r/room?access=public#key', viewerCount: 4, sharingState: 'live' as const };
    know(everyone, [seen(mara, { online: true }), seen(kim, { online: true, hosting })]);
    await openAt('/friends', crew);
    expect(friends().getAllByText(/^(Kim|Mara)$/).map(item => item.textContent)).toEqual(['Kim', 'Mara']);
    expect(friends().getByText('In their room, 5 here')).toBeVisible();
    expect(friends().getByText('LIVE')).toBeVisible();
    expect(friends().getByRole('link', { name: 'Join Kim’s room' })).toHaveAttribute('href', hosting.viewerUrl);
  });

  it('come after requests, and before the way to add one more', async () => {
    know([...everyone, contact('clr-LLLL-MMMM', 'Ola', { confirmed: false, addedAt: Date.now() - 180_000 })], [], ['clr-NNNN-PPPP']);
    await openAt('/friends', crew);
    const [, requests, list] = within(screen.getByRole('main')).getAllByRole('region');
    expect(requests).toHaveAccessibleName('Friend requests');
    expect(within(requests!).getByText('Somebody wants to be friends')).toBeVisible();
    expect(within(requests!).getByText('Waiting for an answer, expires in 7 minutes')).toBeVisible();
    expect(list).toHaveAccessibleName('Your friends');
    expect(screen.queryByRole('textbox', { name: 'Friend code' })).toBeNull();
    press(within(screen.getByRole('main')).getByRole('button', { name: 'Add a friend' }));
    const dialog = within(screen.getByRole('dialog', { name: 'Add a friend' }));
    expect(dialog.getByRole('textbox', { name: 'Friend code' })).toHaveFocus();
    expect(dialog.getByText(identity.friendCode)).toBeVisible();
  });

  it('have the form in the page until there is one', async () => {
    know([]);
    await openAt('/friends', crew);
    const form = within(screen.getByRole('region', { name: 'Add a friend' }));
    expect(form.getByText(identity.friendCode)).toBeVisible();
    fireEvent.change(form.getByRole('textbox', { name: 'Friend code' }), { target: { value: 'mara' } });
    press(form.getByRole('button', { name: 'Send request' }));
    expect(form.getByRole('textbox', { name: 'Friend code' })).toHaveAccessibleDescription('That isn’t a friend code. It looks like clr-ABCD-EFGH.');
    expect(form.getByRole('textbox', { name: 'Friend code' })).toHaveFocus();
  });

  it('have your request only once it went out, and every place says so', async () => {
    onTestFinished(() => contactsStore.remove(mara));
    await openAt('/friends', crew);
    const form = within(screen.getByRole('region', { name: 'Add a friend' }));
    const said = () => form.getAllByRole('status').map(item => item.textContent).join('');
    fireEvent.change(form.getByRole('textbox', { name: 'Friend code' }), { target: { value: mara } });
    press(form.getByRole('button', { name: 'Send request' }));
    expect(said()).toBe('Your request to Mara goes out once you’re connected.');
    const requests = within(screen.getByRole('region', { name: 'Friend requests' }));
    expect(requests.getByText('Not sent yet, expires in 10 minutes')).toBeVisible();
    expect(row('Mara', sidebar())).toHaveAccessibleDescription(only('Not sent yet'));
    act(() => contactsStore.markSent());
    expect(said()).toBe('Request sent to Mara. It waits 10 minutes for an answer.');
    expect(requests.getByText('Waiting for an answer, expires in 10 minutes')).toBeVisible();
    expect(row('Mara', sidebar())).toHaveAccessibleDescription(only('Waiting for an answer'));
    press(requests.getByRole('button', { name: 'Cancel the request to Mara' }));
    expect(said()).toBe('');
  });

  it('can be pinned, renamed and removed', async () => {
    know([contact(mara, 'Mara K')], [seen(mara, { online: true })]);
    const pinned = vi.spyOn(contactsStore, 'pin').mockReturnValue();
    const renamed = vi.spyOn(contactsStore, 'rename').mockReturnValue();
    const removed = vi.spyOn(contactsStore, 'remove').mockReturnValue();
    await openAt('/friends', crew);
    const menu = () => friends().getByRole('button', { name: 'Options for Mara K' });
    pick('Pin', menu());
    expect(pinned).toHaveBeenCalledWith(mara, true);
    pick('Rename', menu());
    const dialog = within(screen.getByRole('dialog', { name: 'Rename Mara K' }));
    expect(dialog.getByRole('textbox', { name: 'Nickname' })).toHaveAccessibleDescription('Only you see it. Leave it empty to call them Mara.');
    fireEvent.change(dialog.getByRole('textbox', { name: 'Nickname' }), { target: { value: 'Mars' } });
    press(dialog.getByRole('button', { name: 'Save name' }));
    expect(renamed).toHaveBeenCalledWith(mara, 'Mars');
    pick('Remove friend', menu());
    expect(removed).not.toHaveBeenCalled();
    press(within(screen.getByRole('dialog', { name: 'Remove Mara K?' })).getByRole('button', { name: 'Remove friend' }));
    expect(removed).toHaveBeenCalledWith(mara);
  });
});

describe('An empty list', () => {
  it('has a button for the one thing to do', async () => {
    know([contact(mara, 'Mara K')], [seen(mara)]);
    const { socket } = await openAt('/', crew);
    press(sidebar().getByRole('link', { name: 'Message a friend' }));
    expect(window.location.pathname).toBe('/friends');
    // The sidebar of a group does the same for whoever may add a channel.
    act(() => socket.push({ ...crew, channels: [] }));
    press(screen.getByRole('button', { name: 'Weekend crew' }));
    const channels = within(screen.getByRole('navigation', { name: 'Weekend crew' }));
    expect(channels.getAllByRole('button', { name: /^Add a/ }).map(item => item.textContent)).toEqual(['Add a text channel', 'Add a voice channel']);
    act(() => socket.push({ ...crew, channels: [], members: [member(you), member(mara, { role: 'owner' })] }));
    expect(channels.queryByRole('button', { name: /^Add a/ })).toBeNull();
    expect(channels.getByText('No text channels yet.')).toBeVisible();
    expect(channels.getByText('No voice channels yet.')).toBeVisible();
  });

  it('offers the first friend, and says where conversations come from', async () => {
    know([]);
    await openAt('/', crew);
    expect(sidebar().getByText('Choose a friend or group member to message.')).toBeVisible();
    press(sidebar().getByRole('button', { name: 'Add a friend' }));
    expect(screen.getByRole('dialog', { name: 'Add a friend' })).toBeVisible();
  });
});
