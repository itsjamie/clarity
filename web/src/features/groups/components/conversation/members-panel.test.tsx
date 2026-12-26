import { act, fireEvent, screen, within } from '@testing-library/react';
import { openGroups } from '@/testing/app';
import { dan, group, mara, member, stubServer, text, voice, you } from '@/testing/groups-server';
import { setMedia, WIDE } from '@/testing/media';
import { press } from '@/testing/press';

const button = (name: string) => screen.getByRole('button', { name });
const panel = () => screen.queryByRole('complementary', { name: 'Members' });
/** Their row in the panel. Under a voice channel in the sidebar they have one too. */
const rowOf = (name: string) => within(panel()!).getByRole('button', { name });
const lounge = { voiceChannelId: 'l' };
const crew = (maraIn: object = lounge) => group({
  channels: [text('t', 'general'), voice('l', 'Lounge')], voiceEnabled: true,
  members: [member(you, { role: 'owner', online: true }), member(mara, { name: 'Mara', role: 'moderator', online: true, ...maraIn }), member(dan, { name: 'Dan' })],
});

beforeEach(stubServer);

it('lists who is in a call first, then everyone else who is here', async () => {
  setMedia(WIDE);
  await openGroups(crew());
  const names = within(panel()!).getAllByRole('group').map(part => part.querySelector('h3')!.textContent);
  expect(names).toEqual(['In Lounge, 1', 'Online, 1', 'Offline, 1']);
  const row = within(screen.getByRole('group', { name: 'In Lounge, 1' })).getByRole('button', { name: 'Mara' });
  expect(row).toHaveAccessibleDescription('Online Moderator');
  press(row);
  const card = screen.getByRole('dialog', { name: 'Mara' });
  expect(card).toHaveTextContent('Moderator of Weekend crew');
  expect(card).toHaveTextContent('In Lounge');
});

it('lists the people of a call in the order of the sidebar', async () => {
  setMedia(WIDE);
  const { members, ...rest } = crew();
  await openGroups({ ...rest, members: members.map(item => ({ ...item, online: true, ...lounge })) });
  const rows = within(screen.getByRole('group', { name: 'In Lounge, 3' })).getAllByRole('button').map(row => row.textContent);
  expect(rows).toEqual(['Me(you)', 'Mara', 'Dan']);
  const beside = within(screen.getByRole('group', { name: 'Voice channels' })).getAllByRole('button').map(row => row.textContent);
  expect(beside.filter(name => rows.includes(name))).toEqual(rows);
});

it('says nothing about who is here while the connection is lost', async () => {
  setMedia(WIDE);
  const { socket } = await openGroups(crew());
  vi.useFakeTimers();
  act(() => socket.close());
  expect(screen.getByRole('group', { name: 'Online, 1' })).toBeVisible();
  act(() => { vi.advanceTimersByTime(1_500); });
  const everyone = within(screen.getByRole('group', { name: 'Everyone, 3' }));
  expect(within(panel()!).getAllByRole('group')).toHaveLength(1);
  expect(everyone.getAllByRole('button').map(row => row.textContent)).toEqual(['Dan', 'Mara', 'Me(you)']);
  expect(everyone.queryByText(/^(On|Off)line$/u)).toBeNull();
  press(everyone.getByRole('button', { name: 'Mara' }));
  const card = screen.getByRole('dialog', { name: 'Mara' });
  expect(card).toHaveTextContent('Moderator of Weekend crew');
  expect(card).not.toHaveTextContent(/line|In Lounge/u);
  vi.useRealTimers();
});

it('leaves an open card alone when that person leaves the call', async () => {
  setMedia(WIDE);
  const { socket } = await openGroups(crew());
  press(rowOf('Mara'));
  socket.push(crew({}));
  expect(screen.getByRole('dialog', { name: 'Mara' })).toBeVisible();
  expect(screen.getByRole('group', { name: 'In Lounge, 1' })).toBeVisible();
  expect(screen.getByRole('dialog', { name: 'Mara' })).not.toHaveTextContent('In Lounge');
  fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
  (document.activeElement as HTMLElement).blur();
  expect(await screen.findByRole('group', { name: 'Online, 2' })).toBeVisible();
});

it('closes over the messages with a press elsewhere, but not with one inside or on its button twice', async () => {
  await openGroups(crew());
  expect(panel()).toBeNull();
  const toggle = button('Members');
  press(toggle);
  expect(panel()).toHaveFocus();
  // A card and what it asks are parts of the panel.
  press(rowOf('Mara'));
  press(screen.getByRole('dialog', { name: 'Mara' }));
  expect(panel()).toBeVisible();
  press(screen.getByRole('textbox', { name: 'Message #general' }));
  expect(panel()).toBeNull();
  press(toggle);
  expect(panel()).toBeVisible();
  press(toggle);
  expect(panel()).toBeNull();
  press(toggle);
  fireEvent.keyDown(panel()!, { key: 'Escape' });
  expect(panel()).toBeNull();
  expect(toggle).toHaveFocus();
});
