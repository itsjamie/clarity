import { act, fireEvent, screen, within } from '@testing-library/react';
import { identityStore } from '@/lib/presence/presence-service';
import { leftRooms } from '@/lib/rooms/left-rooms';
import { openApp, settled } from '@/testing/app';
import { GroupsSocket, identity, invitation, mara, stubInvitation, stubServer } from '@/testing/groups-server';
import { allowScreenSharing } from '@/testing/media';
import { press } from '@/testing/press';

const card = (name: string) => within(screen.getByRole('region', { name }));
const link = () => card('Join with a link').getByLabelText('Link to a room or a group');
const paste = (value: string) => fireEvent.change(link(), { target: { value } });
const join = () => press(card('Join with a link').getByRole('button', { name: 'Join' }));

beforeEach(() => {
  stubServer();
  vi.spyOn(identityStore, 'getSnapshot').mockReturnValue({ ...identity, status: 'absent', friendCode: null, publicKeyBase64: null, createdAt: null });
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('The page for guests', () => {
  it('creates a room right there, and asks nobody who they are', async () => {
    allowScreenSharing();
    const server = vi.fn().mockResolvedValue(new Response(JSON.stringify({ message: 'No room is free.' }), { status: 503 }));
    vi.stubGlobal('fetch', server);
    openApp('/welcome');
    expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('Clarity Share');
    const create = card('Create a room');
    // Friends belong to an identity, and a guest has none.
    expect(create.getAllByRole('radio').map(item => item.closest('label')!.textContent)).toEqual(['Anyone', 'Ask me first', 'Text', 'Motion']);
    press(create.getByRole('button', { name: 'Create room' }));
    expect(await create.findByRole('alert')).toHaveTextContent('No room is free.');
    const [url, request] = server.mock.calls[0] as [string, { body: string }];
    expect(url).toBe('/api/v1/rooms');
    expect(JSON.parse(request.body)).toEqual({ accessPolicy: 'public', expiresInSeconds: 7_200, maximumViewers: 10 });
    expect(GroupsSocket.all).toHaveLength(0);
  });

  it('joins a room with a link', async () => {
    const { router } = openApp('/welcome');
    expect(card('Join with a link').getByRole('button', { name: 'Join' })).toBeDisabled();
    paste('  ' + window.location.origin + '/r/room1234?access=public#secret ');
    expect(link()).not.toHaveAccessibleDescription();
    join();
    await vi.waitFor(() => expect(router.state.location.pathname).toBe('/r/room1234'));
  });

  it.each([
    ['the link into a group', window.location.origin + '/join#' + invitation, '/join', 'You’re invited to Weekend crew'],
    ['the bare code of an invitation', invitation, '/join', 'You’re invited to Weekend crew'],
    ['the link of another device', window.location.origin + '/link#K7QM4RTX9P', '/link', 'Use your groups on this browser?'],
  ])('goes on with %s, and asks there', async (_, value, path, title) => {
    stubInvitation({ id: 'offered', group: 'Weekend crew', members: 5, full: false });
    const { router } = openApp('/welcome');
    paste(value);
    join();
    await vi.waitFor(() => expect(router.state.location.pathname).toBe(path));
    expect(await screen.findByRole('heading', { level: 2 })).toHaveTextContent(title);
    expect(window.location.hash).toBe('');
  });

  it.each([
    ['https://rooms.example/r/room1234?access=public#secret', 'This room is on rooms.example.'],
    ['https://rooms.example/join#' + invitation, 'This link is on rooms.example.'],
  ])('says so before a link leads to another server', (value, words) => {
    openApp('/welcome');
    paste(value);
    expect(link()).toHaveAccessibleDescription(words);
  });

  it.each([
    ['part of a link', window.location.origin + '/r/room1234', /^This link doesn’t work here/],
    ['part of an invitation', window.location.origin + '/join#' + invitation.slice(1), /^This link doesn’t work here/],
    ['anything else', 'hello', 'That isn’t a link. Copy the whole link you were sent, and paste it here.'],
  ])('says what to do with %s', async (_, value, words) => {
    const { router } = openApp('/welcome');
    paste(value);
    expect(link()).toBeValid();
    join();
    expect(link()).toBeInvalid();
    expect(link()).toHaveAccessibleDescription(words);
    expect(link()).toHaveValue(value);
    paste(value + ' ');
    expect(link()).toBeValid();
    await settled();
    expect(router.state.location.pathname).toBe('/welcome');
  });

  it('leads to a name for everything else, and back to Clarity whoever has one', () => {
    const { unmount } = openApp('/welcome');
    expect(card('Groups, messages and friends').getByRole('link', { name: 'Set up Clarity Share' })).toHaveAttribute('href', '/onboarding');
    unmount();
    vi.mocked(identityStore.getSnapshot).mockReturnValue(identity);
    openApp('/welcome');
    expect(card('Welcome back, Me').getByRole('link', { name: 'Open Clarity Share' })).toHaveAttribute('href', '/');
  });

  it('starts with what works on a phone, and says what does not', () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Linux; Android 16) Mobile');
    allowScreenSharing();
    openApp('/welcome');
    expect(screen.getAllByRole('region').map(item => within(item).getByRole('heading').textContent)).toEqual(['Join with a link', 'Groups, messages and friends', 'Create a room']);
    expect(card('Create a room').getByText(/^Phones and tablets can watch a room/)).toBeVisible();
    expect(card('Create a room').queryByRole('button')).toBeNull();
  });
});

it.each([
  ['picks it in the search', 'Add a friend'],
  ['pastes a code into the search', mara],
  ['presses its keys', undefined],
])('leads a guest who %s to a name first, before anybody can be asked to be a friend', async (_, query) => {
  const { router } = openApp('/welcome');
  if (query) {
    fireEvent.keyDown(document.body, { key: 'k', ctrlKey: true });
    const search = screen.getByRole('combobox', { name: 'Search' });
    fireEvent.change(search, { target: { value: query } });
    fireEvent.keyDown(search, { key: 'Enter' });
  } else fireEvent.keyDown(document.body, { key: 'a', ctrlKey: true, shiftKey: true });
  await vi.waitFor(() => expect(router.state.location.pathname).toBe('/onboarding'));
  expect(screen.queryByRole('dialog')).toBeNull();
});

it.each(['absent', 'unsupported'] as const)('leads whoever has no Home back into the room they left (%s)', async status => {
  vi.mocked(identityStore.getSnapshot).mockReturnValue({ ...identity, status, friendCode: null, publicKeyBase64: null, createdAt: null });
  leftRooms.enter('room', Date.now() + 3_600_000);
  leftRooms.leave('room', Date.now() + 60_000);
  const { router } = openApp('/');
  await vi.waitFor(() => expect(router.state.location.pathname).toBe('/welcome'));
  const row = card('Happening now');
  expect(row.getByText('Your room is still open')).toBeVisible();
  expect(row.getByRole('link', { name: 'Go back to your room' })).toHaveAttribute('href', '/present/room');
  const close = row.getByRole('button', { name: 'Close room' });
  close.focus();
  press(close);
  expect(screen.queryByRole('region', { name: 'Happening now' })).toBeNull();
  // The keyboard stays in the page.
  await vi.waitFor(() => expect(screen.getByRole('heading', { level: 1 })).toHaveFocus());
  await act(() => router.navigate('/'));
  await vi.waitFor(() => expect(router.state.location.pathname).toBe('/onboarding'));
});

it('sends everyone without an identity to the first run', async () => {
  const { router } = openApp('/friends');
  await vi.waitFor(() => expect(router.state.location.pathname).toBe('/onboarding'));
  // A browser that can keep no profile says so there, instead of an app where nothing works.
  vi.mocked(identityStore.getSnapshot).mockReturnValue({ ...identity, status: 'unsupported', friendCode: null, publicKeyBase64: null, createdAt: null });
  const second = openApp('/');
  await vi.waitFor(() => expect(second.router.state.location.pathname).toBe('/onboarding'));
  expect(await screen.findAllByText(/^This browser can’t keep a profile/)).not.toHaveLength(0);
});
