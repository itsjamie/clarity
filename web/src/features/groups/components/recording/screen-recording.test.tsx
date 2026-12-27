import { act, fireEvent, screen, within } from '@testing-library/react';
import { openGroups, pick } from '@/testing/app';
import { grant, sidebar } from '@/testing/call';
import { group, mara, member, message, stubServer, text, voice, you } from '@/testing/groups-server';
import { allowPlaying } from '@/testing/playback';
import { press } from '@/testing/press';
import { stubScreen } from '@/testing/recorder';
import { audio } from '@/testing/voice';
import type * as FileTransfer from '../../session/file-transfer';
import { readVideo } from '../../session/read-video';

vi.mock('@/features/voice/voice-engine', () => import('@/testing/voice'));
vi.mock('../../session/read-video');
const transfer = vi.hoisted(() => vi.fn<typeof FileTransfer.transferFile>());
vi.mock('../../session/file-transfer', async original => ({ ...await original<typeof FileTransfer>(), transferFile: transfer }));

const MB = 1024 * 1024;
const file = new File(['film'], 'Screen recording.webm');
const crew = group({
  media: { size: 50 * MB }, voiceEnabled: true, members: [member(you, { role: 'owner' }), member(mara, { name: 'Mara' })],
  channels: [text('t', 'general'), text('n', 'news'), voice('c', 'Lounge')],
});
const button = (name: string) => screen.getByRole('button', { name });
const box = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Message #general' });
const wait = (milliseconds = 0) => act(() => vi.advanceTimersByTimeAsync(milliseconds));
const bar = () => within(screen.getByRole('complementary', { name: 'Screen recording' }));
const look = () => within(screen.getByRole('dialog', { name: 'Your recording' }));
const looks = () => screen.queryByRole('dialog', { name: 'Your recording' });
const close = () => fireEvent(screen.getByRole('dialog'), new Event('cancel', { cancelable: true }));

async function open(roster = crew) {
  const devices = stubScreen();
  const app = await openGroups(roster);
  app.socket.page([message('q', { body: 'How does it look?' })]);
  vi.useFakeTimers();
  return { ...app, devices };
}

async function record({ microphone = false } = {}) {
  pick('Record your screen', button('Attach or record'));
  if (microphone) press(screen.getByRole('switch', { name: 'Include my microphone' }));
  await wait();
  press(button('Choose a screen'));
  await wait();
}

/** The look at a recording of five seconds. */
async function recorded() {
  const app = await open();
  await record();
  await wait(5_000);
  press(button('Stop'));
  await wait();
  return app;
}

beforeEach(() => {
  stubServer();
  allowPlaying();
  vi.mocked(readVideo).mockReset().mockResolvedValue({ file, media: { kind: 'video', milliseconds: 5_000, width: 1280, height: 720 } });
  transfer.mockReset().mockReturnValue(new Promise(() => {}));
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('is offered where the browser can do it and the server has room for it', async () => {
  const { socket } = await open();
  press(button('Attach or record'));
  expect(screen.getByRole('menuitem', { name: 'Record your screen' })).toBeEnabled();
  socket.push({ ...crew, media: { size: 5 * MB } });
  expect(screen.queryByRole('menuitem', { name: 'Record your screen' })).toBeNull();
  socket.push(crew);
  Reflect.deleteProperty(navigator.mediaDevices, 'getDisplayMedia');
  socket.push({ ...crew, name: 'Weekend friends' });
  expect(screen.queryByRole('menuitem', { name: 'Record your screen' })).toBeNull();
});

it('goes on over every page and says how long, until Stop', async () => {
  const { router, devices } = await open();
  await record();
  expect(screen.queryByRole('dialog')).toBeNull();
  await act(() => router.navigate('/settings/appearance'));
  await wait(42_000);
  expect(bar().getByRole('timer')).toHaveTextContent('0:42');
  expect(bar().getByRole('status')).toHaveTextContent(/^Recording your screen$/);
  expect(devices.open).toBe(true);
  press(bar().getByRole('button', { name: 'Stop' }));
  await wait();
  expect(devices.open).toBe(false);
  expect(screen.queryByRole('complementary', { name: 'Screen recording' })).toBeNull();
  expect(look().getByRole('button', { name: 'Send to #general' })).toBeVisible();
  expect(transfer).not.toHaveBeenCalled();
});

it('has the microphone off at first, and says so when it is on', async () => {
  const { devices } = await open();
  pick('Record your screen', button('Attach or record'));
  const included = screen.getByRole('switch', { name: 'Include my microphone' });
  expect(included).not.toBeChecked();
  expect(devices.microphone.getUserMedia).not.toHaveBeenCalled();
  press(included);
  await wait();
  expect(included).toBeChecked();
  press(button('Choose a screen'));
  await wait();
  expect(bar().getByRole('status')).toHaveTextContent('Recording your screen and microphone');
  expect(screen.queryByText(/in the call/)).toBeNull();
});

it('says that nobody in the call hears what is said for the recording', async () => {
  const { socket } = await open();
  press(sidebar().getByRole('button', { name: 'Lounge' }));
  socket.ok(grant());
  await wait();
  act(() => audio.change({ kind: 'connected', muted: false }));
  press(sidebar().getByRole('button', { name: 'general' }));
  pick('Record your screen', button('Attach or record'));
  expect(screen.getByRole('switch', { name: 'Include my microphone' })).toHaveAccessibleDescription('You’ll be muted in the call.');
  press(button('Cancel'));
  audio.mute.mockClear();
  await record({ microphone: true });
  expect(audio.mute).toHaveBeenCalledExactlyOnceWith(true);
  act(() => audio.change({ muted: true }));
  expect(bar().getByText('You’re muted in the call')).toBeVisible();
  act(() => audio.change({ muted: false }));
  expect(bar().queryByText('You’re muted in the call')).toBeNull();
});

it('goes out only with Send, and answers what the next message would', async () => {
  await open();
  press(screen.getByRole('button', { name: /^Reply/ }));
  await record();
  press(button('Stop'));
  await wait();
  // Enter plays it, wherever it lands.
  const position = look().getByRole('slider', { name: 'Position' });
  expect(position).toHaveFocus();
  fireEvent.keyDown(position, { key: 'Enter' });
  await wait();
  expect(look().getByRole('button', { name: 'Pause' })).toBeVisible();
  expect(transfer).not.toHaveBeenCalled();
  press(look().getByRole('button', { name: 'Send to #general' }));
  expect(looks()).toBeNull();
  const [, request, , , parts] = transfer.mock.lastCall!;
  expect(request).toMatchObject({ groupId: 'g', channelId: 't', action: { type: 'uploadMedia', kind: 'video', name: file.name, milliseconds: 5_000, replyTo: { id: 'q', revision: 0 } } });
  expect(parts).toEqual([file]);
  expect(screen.queryByText(/Replying to/)).toBeNull();
  expect(box()).toHaveFocus();
});

it('keeps a screen recording local until a stale reply is canceled in the preview', async () => {
  const { socket } = await open();
  press(screen.getByRole('button', { name: /^Reply/ }));
  await record();
  press(button('Stop'));
  await wait();
  const [general, ...others] = crew.channels;
  socket.push({ ...crew, channels: [{ ...general!, unread: 1 }, ...others] });
  socket.page([]);
  expect(look().getByRole('alert')).toHaveTextContent('The message you’re answering changed or is gone.');
  expect(look().queryByRole('button', { name: 'Send to #general' })).toBeNull();
  expect(transfer).not.toHaveBeenCalled();
  press(look().getByRole('button', { name: 'Cancel reply' }));
  press(look().getByRole('button', { name: 'Send to #general' }));
  expect(transfer).toHaveBeenCalledOnce();
  expect(transfer.mock.lastCall![1].action).toMatchObject({ type: 'uploadMedia', replyTo: undefined });
});

it('waits in the message box when someone closes the look, and stays there when a text goes out', async () => {
  const { socket } = await recorded();
  close();
  expect(looks()).toBeNull();
  expect(box()).toHaveFocus();
  expect(screen.queryByRole('button', { name: 'Send' })).toBeNull();
  fireEvent.keyDown(box(), { key: 'Enter' });
  fireEvent.change(box(), { target: { value: 'On my way' } });
  fireEvent.keyDown(box(), { key: 'Enter' });
  expect(socket.request.command).toMatchObject({ type: 'postMessage', body: 'On my way' });
  expect(transfer).not.toHaveBeenCalled();
  expect(screen.getByText('Screen recording.webm')).toBeVisible();
  press(button('Review and send'));
  press(look().getByRole('button', { name: 'Send to #general' }));
  expect(transfer).toHaveBeenCalledOnce();
  expect(screen.queryByRole('button', { name: 'Review and send' })).toBeNull();
  // One that does not go out can still be saved from the look.
  press(button('Cancel upload'));
  press(button('Review and send'));
  expect(look().getByRole('button', { name: 'Download Screen recording.webm' })).toBeVisible();
});

it.each([
  ['waits', () => {}],
  ['is on its way', () => {
    press(button('Review and send'));
    press(look().getByRole('button', { name: 'Send to #general' }));
  }],
])('can still be saved when its conversation goes while it %s in the message box', async (_, before) => {
  const { socket } = await recorded();
  close();
  before();
  socket.push({ ...crew, channels: [text('n', 'news')] });
  await wait();
  expect(look().getByRole('alert')).toHaveTextContent('Download it to keep it.');
  expect(look().getByRole('button', { name: 'Download' })).toBeVisible();
  // Nobody could send the next one either.
  expect(look().queryByRole('button', { name: 'Record again' })).toBeNull();
  press(look().getByRole('button', { name: 'Discard' }));
  expect(looks()).toBeNull();
});

it('can be looked at as often as someone wants, and leaves nothing behind with Discard', async () => {
  await recorded();
  close();
  press(button('Review and send'));
  expect(look().getByRole('button', { name: 'Send to #general' })).toBeVisible();
  expect(screen.queryByText('Screen recording.webm')).toBeNull();
  close();
  expect(screen.getByText('Screen recording.webm')).toBeVisible();
  expect(box()).toHaveFocus();
  press(button('Review and send'));
  press(look().getByRole('button', { name: 'Discard' }));
  expect(looks()).toBeNull();
  expect(screen.queryByText('Screen recording.webm')).toBeNull();
  expect(button('Attach or record')).toBeEnabled();
});

it.each([
  ['its conversation is gone', { channels: [text('n', 'news')] }],
  ['the server takes no videos anymore', { media: undefined }],
])('can still be saved when %s', async (_, change) => {
  const { socket } = await recorded();
  socket.push({ ...crew, ...change });
  expect(look().getByRole('alert')).toHaveTextContent('You can’t send it to this conversation anymore. Download it to keep it.');
  expect(look().queryByRole('button', { name: /^Send/ })).toBeNull();
  close();
  const save = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
  press(look().getByRole('button', { name: 'Download' }));
  expect(save).toHaveBeenCalledOnce();
  press(look().getByRole('button', { name: 'Discard' }));
  expect(looks()).toBeNull();
});

it('is one at a time, and the other menus say so', async () => {
  const { socket } = await open();
  await record();
  expect(button('Attach or record')).toHaveAttribute('aria-disabled', 'true');
  press(sidebar().getByRole('button', { name: 'news' }));
  socket.page([]);
  press(button('Attach or record'));
  expect(screen.getByRole('menuitem', { name: /Record your screen/ })).toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByText('You’re recording your screen')).toBeVisible();
  expect(screen.getByRole('menuitem', { name: 'Attach a file' })).not.toHaveAttribute('aria-disabled', 'true');
});
