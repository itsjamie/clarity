import { webcrypto } from 'node:crypto';
import { act, cleanup, fireEvent, screen, waitFor } from '@testing-library/react';
import type { GroupCommand } from '@/generated/protocol';
import { rememberInvitation } from '@/features/groups/session/used-invitations';
import { openApp, settled, travel } from '@/testing/app';
import { group, GroupsSocket, identity, invitation, mara, member, playProfile, stubInvitation, stubServer, text, you } from '@/testing/groups-server';
import { setMedia, TOUCH } from '@/testing/media';
import { press } from '@/testing/press';

const link = '/join#' + invitation;
const crew = group({ members: [member(you), member(mara, { name: 'Mara', role: 'owner' })] });
const offer = { id: crew.id, group: 'Weekend crew', members: 5, full: false, from: 'Mara' };
const books = group({ id: 'b', name: 'Book club', channels: [text('u', 'chapters')] });
const redeem: GroupCommand = { type: 'redeem', token: invitation };

const button = (name: string) => screen.getByRole('button', { name });
const title = () => screen.findByRole('heading', { level: 2 });
const field = () => screen.queryByLabelText('Your name');
const type = (value: string) => fireEvent.change(field()!, { target: { value } });
/** The connection that joining needs, up to the code. */
async function arrive(...groups: Parameters<GroupsSocket['roster']>) {
  await waitFor(() => expect(GroupsSocket.all.length).toBeGreaterThan(0));
  await GroupsSocket.last.signIn();
  GroupsSocket.last.roster(...groups);
}
const asked = () => waitFor(() => expect(GroupsSocket.last.commands).toContainEqual(redeem));

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  vi.stubGlobal('crypto', webcrypto);
  stubServer();
  stubInvitation(offer);
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('A link into a group', () => {
  it('takes a new friend in with nothing but a name', async () => {
    const { create } = playProfile();
    openApp(link);
    expect(screen.getByText('Opening the invitation')).toBeInTheDocument();
    expect(await title()).toHaveTextContent('Mara invited you to Weekend crew');
    // The code leaves the address bar at once, and no history entry has it.
    expect(window.location.href).toBe(window.location.origin + '/join');
    expect(JSON.stringify(window.history.state)).not.toContain(invitation);
    expect(screen.getByText('5 members')).toBeVisible();
    // The field takes the keyboard, and a screen reader still says who invited them to what.
    expect(field()).toHaveFocus();
    expect(screen.getByRole('form', { name: 'Mara invited you to Weekend crew' })).toContainElement(field());
    expect(field()).toHaveAccessibleDescription('Friends and people in your groups and rooms see this name.');
    expect(screen.getByRole('switch', { name: 'Show when I’m online or in a call' })).toBeChecked();
    // Nobody is connected before someone decides to join.
    expect(GroupsSocket.all).toHaveLength(0);
    expect(button('Join group')).toBeDisabled();
    type('  ');
    fireEvent.submit(field()!);
    expect(create).not.toHaveBeenCalled();

    type(' Nora ');
    press(button('Join group'));
    expect(button('Join group')).toHaveAttribute('aria-busy', 'true');
    await arrive();
    expect(create).toHaveBeenCalledExactlyOnceWith('Nora');
    await asked();
    GroupsSocket.last.roster(crew);
    expect(await screen.findByRole('heading', { level: 1, name: 'general' })).toBeVisible();
    expect(window.location.pathname).toBe('/groups');
    expect(JSON.stringify([{ ...localStorage }, { ...sessionStorage }, window.history.state])).not.toContain(invitation);
  });

  it('asks someone who is here already for nothing', async () => {
    const { create, rename } = playProfile(identity);
    openApp(link);
    expect(await title()).toHaveTextContent('Mara invited you to Weekend crew');
    expect(await title()).toHaveFocus();
    expect(field()).toBeNull();
    press(screen.getByRole('switch'));
    press(button('Join group'));
    // A second press of the same finger is no second attempt.
    press(button('Join group'));
    // Leaving would not stop it.
    expect(button('Not now')).toBeDisabled();
    await arrive(books);
    await asked();
    GroupsSocket.last.roster(books, crew);
    expect(await screen.findByRole('heading', { level: 1, name: 'general' })).toBeVisible();
    expect(GroupsSocket.last.commands.filter(({ type }) => type === 'redeem')).toEqual([redeem]);
    // The switch was off.
    expect(GroupsSocket.last.commands.map(({ type }) => type)).not.toContain('setShowPresence');
    expect(create).not.toHaveBeenCalled();
    expect(rename).not.toHaveBeenCalled();
  });

  it('asks for a name where linking left a profile without one', async () => {
    const { create, rename } = playProfile({ displayName: null });
    openApp(link);
    await title();
    expect(button('Join group')).toBeDisabled();
    type('Nora');
    press(button('Join group'));
    expect(rename).toHaveBeenCalledExactlyOnceWith('Nora');
    expect(create).not.toHaveBeenCalled();
    // The field stays, so nothing moves while it works.
    expect(field()).toHaveValue('Nora');
    await arrive();
    await asked();
  });

  it('leaves someone be who took their name back', async () => {
    playProfile({ displayName: '' });
    openApp(link);
    await title();
    expect(field()).toBeNull();
    expect(button('Join group')).toBeEnabled();
  });

  it('still works after the page was dropped or loaded again', async () => {
    openApp(link);
    await title();
    cleanup();
    openApp('/join');
    expect(await title()).toHaveTextContent('Mara invited you to Weekend crew');
  });

  it('gives way to another link that opens in the same tab', async () => {
    const server = stubInvitation({ id: 'offered', group: 'Weekend crew', members: 5, full: false });
    openApp(link);
    expect(await title()).toHaveTextContent('You’re invited to Weekend crew');
    server.mockImplementation(() => Promise.resolve(Response.json({ id: 'offered', group: 'Book club', members: 1, full: false })));
    const other = 'fedcba9876543210fedcba9876543210';
    await travel(() => { window.location.hash = other; });
    expect(await screen.findByRole('heading', { name: 'You’re invited to Book club' })).toBeVisible();
    expect(screen.getByText('1 member')).toBeVisible();
    expect(server.mock.lastCall![1]!.body).toBe(JSON.stringify({ code: other }));
    expect(window.location.hash).toBe('');
  });

  it('shows a name of a group or a person as nothing but text', async () => {
    stubInvitation({ id: 'offered', group: '<b>Crew</b>', members: 2, full: false, from: '\u202Eevil' });
    openApp(link);
    expect(await title()).toHaveTextContent('\u202Eevil invited you to <b>Crew</b>');
    expect((await title()).querySelectorAll('bdi')).toHaveLength(2);
  });

  it('works with a server that tells nothing about it', async () => {
    vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(new Response('', { status: 404 }))));
    openApp(link);
    expect(await title()).toHaveTextContent('You’re invited to a group');
    expect(screen.queryByText(/member/)).toBeNull();
    expect(button('Join group')).toBeEnabled();
  });
});

describe('A link into a group that leads nowhere', () => {
  it('says so, and leads Home', async () => {
    stubInvitation();
    openApp(link);
    expect(await title()).toHaveTextContent('This invitation no longer works');
    expect(await title()).toHaveFocus();
    expect(screen.getByText('Each one is for one person and a limited time. Ask for a new one.')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Join group' })).toBeNull();
    press(button('Go to Home'));
    expect(window.location.pathname).toBe('/');
  });

  it.each(['/join', '/join#', '/join#0123', '/join#K7QM4-RTX9P'])('says that %s is incomplete', async address => {
    openApp(address);
    expect(await title()).toHaveTextContent('This link is incomplete');
    expect(screen.getByText('Open the whole link you were sent, or ask for a new one.')).toBeVisible();
    expect(window.location.hash).toBe('');
  });

  it('does not go on with an earlier link when the new one is broken', async () => {
    openApp(link);
    await title();
    cleanup();
    openApp('/join#0123');
    expect(await title()).toHaveTextContent('This link is incomplete');
  });

  it('can be looked at again after a server that did not answer', async () => {
    const server = stubInvitation(offer).mockRejectedValueOnce(new TypeError('Failed to fetch')).mockResolvedValueOnce(new Response('', { status: 429 }));
    openApp(link);
    expect(await title()).toHaveTextContent('Can’t reach the server');
    expect(screen.getByText('Check your connection, then try again.')).toBeVisible();
    press(button('Try again'));
    expect(await screen.findByRole('heading', { name: 'The server is busy' })).toHaveFocus();
    press(button('Try again'));
    // The button that was pressed is gone, and nothing else would say that there is something to join now.
    expect(await screen.findByRole('heading', { name: 'Mara invited you to Weekend crew' })).toHaveFocus();
    expect(server).toHaveBeenCalledTimes(3);
  });

  it('looks again by itself once the browser is online', async () => {
    stubInvitation(offer).mockRejectedValueOnce(new TypeError('Failed to fetch'));
    openApp(link);
    expect(await title()).toHaveTextContent('Can’t reach the server');
    act(() => { window.dispatchEvent(new Event('online')); });
    expect(await screen.findByRole('heading', { name: 'Mara invited you to Weekend crew' })).toBeVisible();
  });

  it('knows someone who comes back with the link that let them in', async () => {
    await rememberInvitation(invitation, crew.id);
    stubInvitation();
    openApp(link);
    await arrive(books, crew);
    expect(await title()).toHaveTextContent('You’re already in Weekend crew');
    press(button('Open group'));
    expect(await screen.findByRole('heading', { level: 1, name: 'general' })).toBeVisible();
  });

  it('says where to open it in a browser that blocks site data, instead of showing nothing', async () => {
    // Even a look at the storage throws there, and the app looked while it was loaded.
    for (const name of ['localStorage', 'sessionStorage'] as const) {
      vi.spyOn(window, name, 'get').mockImplementation(() => { throw new DOMException('Access is denied for this document.', 'SecurityError'); });
    }
    vi.resetModules();
    const fresh = await import('@/testing/app');
    fresh.openApp(link);
    expect(await screen.findByRole('heading', { name: 'Open this invitation in another browser' })).toBeVisible();
    expect(window.location.href).toBe(window.location.origin + '/join');
    expect(button('Copy link')).toBeEnabled();
  });

  it('is of use in another browser where this one keeps no profile', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('navigator', Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } }));
    playProfile({ status: 'unsupported' });
    openApp(link);
    expect(await title()).toHaveTextContent('Open this invitation in another browser');
    expect(screen.queryByRole('button', { name: 'Join group' })).toBeNull();
    press(button('Copy link'));
    expect(writeText).toHaveBeenCalledExactlyOnceWith(window.location.origin + link);
    await settled();
  });
});

describe('Joining with a link', () => {
  async function join(...groups: Parameters<GroupsSocket['roster']>) {
    openApp(link);
    await title();
    press(button('Join group'));
    await arrive(...groups);
    await asked();
    return GroupsSocket.last;
  }

  it('says who is in the group already', async () => {
    (await join(crew)).refuse('conflict');
    expect(await screen.findByRole('heading', { name: 'You’re already in Weekend crew' })).toHaveFocus();
    press(button('Open group'));
    expect(await screen.findByRole('heading', { level: 1, name: 'general' })).toBeVisible();
  });

  it('says who may not join', async () => {
    (await join()).refuse('forbidden');
    expect(await screen.findByRole('heading', { name: 'You can’t join Weekend crew' })).toHaveFocus();
    expect(screen.getByText('Ask whoever runs the group if you think this is a mistake.')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Join group' })).toBeNull();
  });

  it('says when someone else was faster', async () => {
    (await join()).refuse('invalidInvite');
    expect(await screen.findByRole('heading', { name: 'This invitation no longer works' })).toHaveFocus();
  });

  it('keeps the way in while the group is full', async () => {
    stubInvitation({ ...offer, members: 32, full: true });
    const socket = await join();
    socket.refuse('limitReached');
    expect(await screen.findByRole('alert')).toHaveTextContent('This group is full. Ask Mara to make room, then try again.');
    press(button('Join group'));
    await waitFor(() => expect(socket.commands.filter(({ type }) => type === 'redeem')).toHaveLength(2));
    expect(screen.queryByRole('alert')).toBeNull();
    socket.roster(crew);
    expect(await screen.findByRole('heading', { level: 1, name: 'general' })).toBeVisible();
  });

  it('says so when this browser keeps no profile, and lets the name be changed', async () => {
    const { create } = playProfile();
    create.mockRejectedValueOnce(new Error('QuotaExceededError'));
    openApp(link);
    await title();
    type('Nora');
    press(button('Join group'));
    expect(await screen.findByRole('alert')).toHaveTextContent('This browser couldn’t save your profile. Leave private browsing, or use another browser.');
    expect(field()).toHaveValue('Nora');
    type('Nora K');
    expect(screen.queryByRole('alert')).toBeNull();
    press(button('Join group'));
    await arrive();
    expect(create).toHaveBeenLastCalledWith('Nora K');
    await asked();
  });

  it('is up to the person: they can go on without the group', async () => {
    openApp(link);
    await title();
    press(button('Not now'));
    expect(window.location.pathname).toBe('/');
    expect(GroupsSocket.last.commands).not.toContainEqual(redeem);
    // The tab does not keep what someone turned down.
    expect(JSON.stringify({ ...sessionStorage })).not.toContain(invitation);
    // Someone new has nowhere to go from here yet.
    cleanup();
    playProfile();
    openApp(link);
    await title();
    expect(screen.queryByRole('button', { name: 'Not now' })).toBeNull();
  });
});

describe('The desktop app', () => {
  it('can take the invitation at a computer', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('navigator', Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } }));
    openApp(link);
    await title();
    expect(screen.getByRole('link', { name: 'Open it there.' })).toHaveAttribute('href', 'clarity-share:' + window.location.origin + link);
    press(button('Copy link'));
    expect(writeText).toHaveBeenCalledExactlyOnceWith(window.location.origin + link);
    await settled();
  });

  it('is no matter for a phone', async () => {
    setMedia(TOUCH);
    openApp(link);
    await title();
    expect(screen.queryByText(/desktop app/)).toBeNull();
  });
});
