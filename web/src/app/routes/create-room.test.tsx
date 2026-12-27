import { act, fireEvent, screen, within } from '@testing-library/react';
import type { CreateRoomResponse } from '@/generated/protocol';
import { contactsStore } from '@/lib/presence/presence-service';
import { clearPresenterCredentials, loadPresenterCredentials } from '@/lib/storage/session-storage';
import { openAt, settled } from '@/testing/app';
import { dan, mara, stubServer } from '@/testing/groups-server';
import { allowScreenSharing } from '@/testing/media';
import { press } from '@/testing/press';

const room: CreateRoomResponse = {
  protocolVersion: 5, roomId: 'ABCDEFGH', presenterSecret: 'secret', presenterPath: '/present/ABCDEFGH', viewerUrl: 'http://localhost:3000/r/ABCDEFGH?access=public#key',
  expiresAt: '2026-12-24T12:00:00Z', maximumViewers: 10, accessPolicy: 'public',
};
const contact = (code: string, name: string, confirmed = true) => ({ code, name, addedAt: 1, confirmed });

/** What the server was asked for, and how it answers. */
const server = vi.fn<(url: string, request: RequestInit) => Promise<Response>>();
const asked = () => JSON.parse(server.mock.lastCall![1].body as string) as unknown;

const form = () => within(screen.getByRole('dialog', { name: 'Create a room' }));
const button = (name: string) => form().getByRole('button', { name });
const choose = (name: string) => press(form().getByRole('radio', { name }));

async function open() {
  const app = await openAt('/');
  press(screen.getByRole('button', { name: 'Create a room' }));
  return app;
}

beforeEach(() => {
  stubServer();
  server.mockReset().mockImplementation(async () => Promise.resolve(new Response(JSON.stringify(room))));
  vi.stubGlobal('fetch', server);
  allowScreenSharing();
});
afterEach(() => {
  clearPresenterCredentials(room.roomId);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it('opens the new room, and closes', async () => {
  const { router } = await open();
  expect(form().getByRole('radio', { name: 'Anyone' })).toHaveFocus();
  expect(form().queryByLabelText('Viewer limit')).toBeNull();
  fireEvent.change(form().getByLabelText('Closes after'), { target: { value: '4' } });
  press(button('Create room'));
  expect(asked()).toEqual({ accessPolicy: 'public', expiresInSeconds: 14_400, maximumViewers: 10 });
  await vi.waitFor(() => expect(router.state.location.pathname).toBe('/present/ABCDEFGH'));
  await vi.waitFor(() => expect(screen.queryByRole('dialog', { name: 'Create a room' })).toBeNull());
  expect(loadPresenterCredentials('ABCDEFGH')).toMatchObject({ presenterSecret: 'secret' });
});

it('asks how many can come, unless anyone may', async () => {
  vi.spyOn(contactsStore, 'getSnapshot').mockReturnValue({ contacts: [contact(mara, 'Mara')] });
  await open();
  choose('Ask me first');
  expect(form().getByText('People wait until you let them in.')).toBeVisible();
  expect(form().getByLabelText('Viewer limit')).toHaveValue('4');
  fireEvent.change(form().getByLabelText('Viewer limit'), { target: { value: '6' } });
  choose('Friends only');
  expect(form().getByLabelText('Viewer limit')).toHaveValue('10');
  fireEvent.change(form().getByLabelText('Viewer limit'), { target: { value: '3' } });
  choose('Anyone');
  expect(form().queryByLabelText('Viewer limit')).toBeNull();
  // Each keeps its own number.
  choose('Friends only');
  expect(form().getByLabelText('Viewer limit')).toHaveValue('3');
  choose('Ask me first');
  press(button('Create room'));
  expect(asked()).toEqual({ accessPolicy: 'approvalRequired', expiresInSeconds: 7_200, maximumViewers: 6 });
  await settled();
});

it('lets in the friends you pick, all of them at once if you like', async () => {
  vi.spyOn(contactsStore, 'getSnapshot').mockReturnValue({ contacts: [contact(mara, 'Mara'), contact(dan, 'Dan'), contact('clr-GGGG-HHHH', 'Sent', false)] });
  await open();
  choose('Friends only');
  // A request that nobody answered yet makes no friend.
  expect(form().getAllByRole('checkbox').map(box => box.closest('label')!.textContent)).toEqual(['DDan', 'MMara']);
  expect(button('Create room')).toBeDisabled();
  expect(button('Create room')).toHaveAccessibleDescription(/Choose at least one friend/);
  press(button('Select all'));
  expect(button('Create room')).toHaveAccessibleDescription('Only the 2 selected friends can join.');
  press(form().getByRole('checkbox', { name: /Dan/ }));
  expect(button('Select all')).toBeVisible();
  fireEvent.change(form().getByLabelText('Viewer limit'), { target: { value: '2' } });
  press(button('Create room'));
  expect(asked()).toMatchObject({ accessPolicy: 'friendsOnly', allowedFriendCodes: [mara], maximumViewers: 2 });
  await settled();
});

it('never invites someone who has disappeared from the checklist', async () => {
  const contacts = vi.spyOn(contactsStore, 'getSnapshot').mockReturnValue({
    contacts: [contact(mara, 'Mara'), contact(dan, 'Dan')],
  });
  await open();
  choose('Friends only');
  press(form().getByRole('checkbox', { name: /Dan/ }));
  contacts.mockReturnValue({ contacts: [contact(mara, 'Mara')] });
  fireEvent.change(form().getByLabelText('Closes after'), { target: { value: '4' } });
  expect(form().queryByRole('checkbox', { name: /Dan/ })).toBeNull();
  expect(button('Create room')).toBeDisabled();
  fireEvent.submit(button('Create room').closest('form')!);
  expect(server).not.toHaveBeenCalled();
  press(form().getByRole('checkbox', { name: /Mara/ }));
  press(button('Create room'));
  expect(asked()).toMatchObject({ accessPolicy: 'friendsOnly', allowedFriendCodes: [mara] });
  await settled();
});

it('keeps the requested access and quality visible until the server answers, with Cancel available', async () => {
  let answer!: (response: Response) => void;
  server.mockImplementation(() => new Promise(resolve => { answer = resolve; }));
  await open();
  choose('Ask me first');
  press(button('Create room'));
  expect(form().getByRole('radio', { name: 'Anyone' })).toBeDisabled();
  expect(form().getByRole('radio', { name: 'Ask me first' })).toBeChecked();
  expect(form().getByRole('radio', { name: 'Motion' })).toBeDisabled();
  expect(form().getByLabelText('Viewer limit')).toBeDisabled();
  expect(button('Cancel')).toBeEnabled();
  answer(new Response(JSON.stringify({ message: 'No room is free.' }), { status: 503 }));
  expect(await form().findByRole('alert')).toHaveTextContent('No room is free.');
  expect(form().getByRole('radio', { name: 'Anyone' })).toBeEnabled();
  expect(form().getByLabelText('Viewer limit')).toBeEnabled();
});

it('says that nobody could join a room for friends without any', async () => {
  await open();
  choose('Friends only');
  expect(form().getByText(/^You have no friends here yet/)).toBeVisible();
  expect(button('Create room')).toBeDisabled();
});

it('says why there is no room, keeps your choices and lets you try again', async () => {
  server.mockResolvedValueOnce(new Response(JSON.stringify({ message: 'No room is free.' }), { status: 503 })).mockRejectedValueOnce(new Error('offline'));
  const { router } = await open();
  choose('Ask me first');
  press(button('Create room'));
  expect(await form().findByRole('alert')).toHaveTextContent('No room is free.');
  expect(form().getByRole('radio', { name: 'Ask me first' })).toBeChecked();
  press(button('Create room'));
  expect(form().queryByRole('alert')).toBeNull();
  expect(await form().findByRole('alert')).toHaveTextContent('Can’t reach the server. Check your connection and try again.');
  press(button('Create room'));
  await vi.waitFor(() => expect(router.state.location.pathname).toBe('/present/ABCDEFGH'));
});

it.each([
  ['Cancel', () => press(button('Cancel'))],
  ['Esc', () => fireEvent(screen.getByRole('dialog', { name: 'Create a room' }), new Event('cancel', { cancelable: true }))],
])('opens no room when %s closes the dialog while the room is being created', async (_, close) => {
  let answer!: (response: Response) => void;
  server.mockImplementation(() => new Promise(resolve => { answer = resolve; }));
  const { router } = await open();
  press(button('Create room'));
  expect(button('Create room')).toHaveAttribute('aria-busy', 'true');
  close();
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(server.mock.lastCall![1].signal!.aborted).toBe(true);
  // The server may have been faster.
  await act(async () => {
    answer(new Response(JSON.stringify(room)));
    await new Promise(resolve => { setTimeout(resolve, 20); });
  });
  expect(router.state.location.pathname).toBe('/');
  expect(loadPresenterCredentials('ABCDEFGH')).toBeNull();
});

it('is not offered on a phone, and explains itself where someone finds it anyway', async () => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Linux; Android 16) Mobile');
  await openAt('/');
  expect(screen.queryByRole('button', { name: 'Create a room' })).toBeNull();
  fireEvent.keyDown(document.body, { key: 'k', ctrlKey: true });
  expect(screen.queryByRole('option', { name: /Create a room/ })).toBeNull();
  expect(screen.getByRole('option', { selected: true })).toHaveAccessibleName('Join with a link or code');
  fireEvent.change(screen.getByRole('combobox', { name: 'Search' }), { target: { value: 'create a room' } });
  const help = screen.getByRole('option', { name: /Create a room/ });
  expect(within(help).getByText('Requires a computer')).toBeVisible();
  press(help);
  expect(form().getByText('Phones and tablets can watch a room, but can’t share their screen. Create the room on a computer.')).toBeVisible();
  expect(form().queryByRole('button', { name: 'Create room' })).toBeNull();
  press(button('Close'));
  expect(screen.queryByRole('dialog')).toBeNull();
});
