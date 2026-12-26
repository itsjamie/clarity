import { act, screen, within } from '@testing-library/react';
import { openGroups } from '@/testing/app';
import { sidebar } from '@/testing/call';
import { group, message, stubServer, text } from '@/testing/groups-server';
import { press } from '@/testing/press';
import { stubSpeakers } from '@/testing/recorder';
import type * as FileTransfer from '../../session/file-transfer';

vi.mock('../../session/file-transfer', async original => ({
  ...await original<typeof FileTransfer>(), transferFile: () => Promise.resolve(new Blob(['sound'])),
}));

const crew = group({ channels: [text('t', 'general'), text('n', 'news')] });
const spoken = message('v', { media: { type: 'available', kind: 'voice', name: 'Voice message.webm', size: 5, milliseconds: 72_000, poster: false, expiresAt: 1 } });
const strip = () => screen.queryByRole('group', { name: 'Now playing' });

/** Listens to a message in #general, and goes to #news. */
async function open() {
  const speakers = stubSpeakers();
  const app = await openGroups(crew);
  app.socket.page([spoken]);
  press(screen.getByRole('button', { name: 'Play' }));
  await act(() => vi.waitFor(() => expect(speakers.heard).toBeDefined()));
  expect(strip()).toBeNull();
  press(sidebar().getByRole('button', { name: 'news' }));
  app.socket.page([]);
  return { ...app, speakers };
}

beforeEach(stubServer);
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it('leads back to a voice message that goes on in another channel', async () => {
  const { speakers } = await open();
  expect(speakers.heard).toBeDefined();
  press(within(strip()!).getByRole('button', { name: 'Voice message in #general' }));
  expect(await screen.findByRole('textbox', { name: 'Message #general' })).toBeVisible();
  // Its card is on the page again.
  expect(strip()).toBeNull();
  expect(screen.getByRole('button', { name: 'Pause' })).toBeVisible();
  expect(speakers.heard).toBeDefined();
});

it('can be paused and stopped from there', async () => {
  const { speakers } = await open();
  speakers.sound.currentTime = 3;
  await within(strip()!).findByText(/^0:03/);
  press(within(strip()!).getByRole('button', { name: 'Pause' }));
  expect(speakers.heard).toBeUndefined();
  expect(within(strip()!).getByRole('button', { name: 'Play' })).toBeVisible();
  press(within(strip()!).getByRole('button', { name: 'Stop listening' }));
  expect(strip()).toBeNull();
  expect(speakers.files.size).toBe(0);
});

it('is gone once the message is over', async () => {
  const { speakers } = await open();
  act(() => speakers.sound.tell('ended'));
  expect(strip()).toBeNull();
});
