import { act, fireEvent, screen, within } from '@testing-library/react';
import { article, openGroups, pick } from '@/testing/app';
import { grant, sidebar } from '@/testing/call';
import { group, mara, member, message, stubServer, text, voice, you } from '@/testing/groups-server';
import { layMessages } from '@/testing/message-list';
import { press } from '@/testing/press';
import { stubMicrophone, stubSpeakers } from '@/testing/recorder';
import { audio } from '@/testing/voice';
import { TransferError } from '../../session/file-transfer';
import type * as FileTransfer from '../../session/file-transfer';

vi.mock('@/features/voice/voice-engine', () => import('@/testing/voice'));
const transfer = vi.hoisted(() => vi.fn<typeof FileTransfer.transferFile>());
vi.mock('../../session/file-transfer', async original => ({ ...await original<typeof FileTransfer>(), transferFile: transfer }));

const crew = group({
  media: { size: 1_000_000 }, voiceEnabled: true, members: [member(you, { role: 'owner' }), member(mara, { name: 'Mara' })],
  channels: [text('t', 'general'), text('n', 'news'), voice('c', 'Lounge')],
});
const button = (name: string) => screen.getByRole('button', { name });
const box = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Message #general' });
const recorder = () => screen.getByRole('group', { name: 'Voice message' });
const wait = (milliseconds = 0) => act(() => vi.advanceTimersByTimeAsync(milliseconds));
/** What the server got: the facts first, and then the file. */
const sent = () => {
  const [, request, , , parts] = transfer.mock.lastCall!;
  return { ...request.action, file: parts![0] };
};

/** A channel in a browser that can record. */
async function open(messages = [message('q', { body: 'Which tent?' })]) {
  const microphone = stubMicrophone();
  const speakers = stubSpeakers();
  const app = await openGroups(crew);
  app.socket.page(messages);
  vi.useFakeTimers();
  return { ...app, microphone, speakers };
}

/** Records for two seconds. */
async function record() {
  pick('Record a voice message', button('Attach or record'));
  await wait(2_000);
}

beforeEach(() => {
  stubServer();
  transfer.mockReset().mockReturnValue(new Promise(() => {}));
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it('takes the place of the text, and can be heard before it is sent', async () => {
  const { microphone, speakers } = await open();
  await record();
  expect(recorder()).toHaveFocus();
  expect(screen.queryByRole('textbox', { name: 'Message #general' })).toBeNull();
  expect(screen.getByRole('timer')).toHaveTextContent('0:02');
  expect(microphone.listens).toBe(true);
  press(button('Stop'));
  await wait(200);
  expect(microphone.listens).toBe(false);
  expect(screen.queryByRole('button', { name: 'Stop' })).toBeNull();
  press(button('Play'));
  await wait();
  expect(speakers.heard).toMatchObject({ name: 'Voice message.webm' });
  expect(transfer).not.toHaveBeenCalled();
  press(button('Send'));
  // What is on its way is not heard anymore.
  expect(speakers.heard).toBeUndefined();
  expect(sent()).toMatchObject({ type: 'uploadMedia', kind: 'voice', name: 'Voice message.webm', milliseconds: 2_200, body: 'Voice message (0:02)', poster: 0 });
  expect(box()).toHaveFocus();
  expect(screen.getByText('Voice message (0:02)')).toBeVisible();
});

it('goes out with what it answers, and leaves the text where it was', async () => {
  const { microphone } = await open();
  fireEvent.change(box(), { target: { value: 'The green one' } });
  press(within(article('Which tent?')).getByRole('button', { name: 'Reply' }));
  await record();
  expect(screen.getByText(/^Replying to/u)).toHaveTextContent('Replying to Mara: Which tent?');
  press(button('Send'));
  await wait(200);
  expect(microphone.listens).toBe(false);
  expect(sent()).toMatchObject({ type: 'uploadMedia', replyTo: { id: 'q', revision: 0 } });
  expect(box()).toHaveValue('The green one');
});

it('goes out although what it answers is gone, so Send always closes the microphone', async () => {
  const { microphone, socket } = await open();
  press(within(article('Which tent?')).getByRole('button', { name: 'Reply' }));
  await record();
  const [general, ...others] = crew.channels;
  socket.push({ ...crew, channels: [{ ...general!, unread: 1 }, ...others] });
  socket.page([]);
  expect(screen.getByText('The message you’re answering changed or is gone.')).toBeVisible();
  expect(recorder()).toHaveAccessibleDescription(/Sending will post your recording on its own\./u);
  press(button('Send'));
  await wait(200);
  expect(microphone.listens).toBe(false);
  expect(sent()).toMatchObject({ type: 'uploadMedia', replyTo: undefined });
});

it('leads to the end of the conversation, where it will be', async () => {
  layMessages();
  await open(Array.from({ length: 30 }, (_, n) => message('m' + n, { body: 'Message ' + n, sentAt: 1_790_000_000 + n })));
  const further = () => screen.queryByRole('button', { name: 'Jump to latest' });
  fireEvent.keyDown(box(), { key: 'PageUp' });
  await record();
  expect(further()).toBeVisible();
  let arrive!: () => void;
  transfer.mockReturnValue(new Promise(resolve => { arrive = () => resolve(new Blob()); }));
  press(button('Send'));
  await wait(200);
  expect(sent()).toMatchObject({ type: 'uploadMedia' });
  expect(further()).toBeNull();
  // Whoever goes up again meanwhile stays there.
  fireEvent.keyDown(box(), { key: 'PageUp' });
  arrive();
  await wait();
  expect(screen.queryByRole('button', { name: 'Cancel upload' })).toBeNull();
  expect(further()).toBeVisible();
});

it('goes away with Escape, and with it the microphone', async () => {
  const { microphone } = await open();
  await record();
  fireEvent.keyDown(recorder(), { key: 'Escape' });
  await wait();
  expect(microphone.listens).toBe(false);
  expect(box()).toHaveFocus();
  // The same after it stopped.
  await record();
  press(button('Stop'));
  await wait(200);
  fireEvent.keyDown(recorder(), { key: 'Escape' });
  expect(box()).toHaveFocus();
  expect(screen.queryByText(/^Voice message/u)).toBeNull();
  expect(transfer).not.toHaveBeenCalled();
});

it('leaves Escape to the system when another key goes with it', async () => {
  const { microphone } = await open();
  await record();
  for (const held of ['ctrlKey', 'altKey', 'shiftKey']) fireEvent.keyDown(recorder(), { key: 'Escape', [held]: true });
  await wait();
  expect(microphone.listens).toBe(true);
  expect(recorder()).toHaveFocus();
});

it('is sent with Enter, but not by the one that was meant for the menu', async () => {
  await open();
  pick('Record a voice message', button('Attach or record'));
  await wait(200);
  expect(button('Send')).toHaveAttribute('aria-disabled', 'true');
  fireEvent.keyDown(recorder(), { key: 'Enter' });
  await wait(1_000);
  expect(screen.getByRole('timer')).toHaveTextContent('0:01');
  expect(button('Send')).not.toHaveAttribute('aria-disabled');
  // A control that someone reached with the keyboard takes it for itself.
  act(() => button('Stop').focus());
  fireEvent.keyDown(button('Stop'), { key: 'Enter' });
  act(() => recorder().focus());
  fireEvent.keyDown(recorder(), { key: 'Enter', repeat: true });
  await wait(200);
  expect(transfer).not.toHaveBeenCalled();
  // The box that comes back has the focus, and gets nothing of the key.
  expect(fireEvent.keyDown(recorder(), { key: 'Enter' })).toBe(false);
  await wait(200);
  expect(sent()).toMatchObject({ type: 'uploadMedia' });
});

it('is sent with Enter wherever the last click went', async () => {
  // Here every focus is one from the keyboard. A browser knows a click.
  const { matches } = Element.prototype;
  vi.spyOn(Element.prototype, 'matches').mockImplementation(function (this: Element, selectors) {
    return !selectors.includes(':focus-visible') && matches.call(this, selectors);
  });
  const { microphone } = await open();
  await record();
  const channel = sidebar().getByRole('button', { name: 'general' });
  press(channel);
  expect(channel).toHaveFocus();
  fireEvent.keyDown(channel, { key: 'Enter' });
  await wait(200);
  expect(microphone.listens).toBe(false);
  expect(sent()).toMatchObject({ type: 'uploadMedia' });
});

it.each([
  ['clicks on Send', () => fireEvent.click(button('Send'), { detail: 1, clientX: 5, clientY: 5 })],
  ['presses Enter', () => fireEvent.keyDown(document.activeElement!, { key: 'Enter' })],
])('takes no text with it when someone %s twice', async (_, send) => {
  const { socket } = await open();
  fireEvent.change(box(), { target: { value: 'half a sent' } });
  await record();
  send();
  await wait(200);
  expect(sent()).toMatchObject({ type: 'uploadMedia' });
  expect(box()).toHaveValue('half a sent');
  // The text is back only now, and its own Send with it.
  const post = { type: 'postMessage', body: 'half a sent' };
  await wait(350);
  send();
  expect(socket.commands).not.toContainEqual(expect.objectContaining(post));
  await wait(400);
  send();
  expect(socket.request.command).toMatchObject(post);
});

it('goes on with the keyboard after Stop, and a second Enter there sends nothing', async () => {
  await open();
  await record();
  button('Stop').focus();
  fireEvent.click(button('Stop'));
  await wait(200);
  expect(recorder()).toHaveFocus();
  fireEvent.keyDown(recorder(), { key: 'Enter' });
  expect(transfer).not.toHaveBeenCalled();
  await wait(200);
  fireEvent.keyDown(recorder(), { key: 'Enter' });
  expect(sent()).toMatchObject({ type: 'uploadMedia' });
});

it('says why there is no recording, and gives the text back', async () => {
  const { microphone } = await open();
  microphone.getUserMedia.mockRejectedValue(new DOMException('', 'NotAllowedError'));
  await record();
  expect(screen.getByRole('alert')).toHaveTextContent('Your browser blocks the microphone. Allow it for this site, then try again.');
  expect(box()).toHaveFocus();
  expect(button('Attach or record')).not.toHaveAttribute('aria-disabled');
});

it('waits in its channel when someone goes to another one', async () => {
  const { microphone, socket } = await open();
  await record();
  press(sidebar().getByRole('button', { name: 'news' }));
  await wait();
  expect(microphone.listens).toBe(false);
  socket.page([]);
  expect(screen.getByRole('textbox', { name: 'Message #news' })).toBeVisible();
  press(sidebar().getByRole('button', { name: 'general' }));
  await wait();
  expect(within(recorder()).getByRole('button', { name: 'Play' })).toBeVisible();
  expect(screen.getByText('The recording stopped when you left.')).toBeVisible();
  press(button('Send'));
  expect(sent()).toMatchObject({ type: 'uploadMedia', milliseconds: 2_000 });
});

it('waits when someone plays another message, so nothing sounds into it', async () => {
  const media = { type: 'available', kind: 'voice', name: 'Voice message.webm', size: 5, milliseconds: 4_000, poster: false, expiresAt: 1 } as const;
  const { microphone } = await open([message('v', { body: 'Voice message (0:04)', media })]);
  await record();
  press(button('Play'));
  expect(microphone.listens).toBe(false);
  await wait();
  expect(within(recorder()).getByRole('button', { name: 'Play' })).toBeVisible();
  expect(screen.getByText('The recording stopped when you played something.')).toBeVisible();
});

it('comes back when someone cancels it on its way, because it exists nowhere else', async () => {
  await open();
  await record();
  press(button('Send'));
  await wait(200);
  expect(button('Attach or record')).toHaveAttribute('aria-disabled', 'true');
  press(button('Cancel upload'));
  expect(within(recorder()).getByRole('button', { name: 'Play' })).toBeVisible();
  expect(transfer.mock.lastCall![3].aborted).toBe(true);
  press(button('Cancel'));
  expect(box()).toHaveFocus();
  expect(button('Attach or record')).not.toHaveAttribute('aria-disabled');
});

it('still answers the message after someone canceled its upload', async () => {
  await open();
  press(within(article('Which tent?')).getByRole('button', { name: 'Reply' }));
  await record();
  press(button('Send'));
  await wait(200);
  const first = sent();
  expect(first).toMatchObject({ replyTo: { id: 'q' } });
  expect(screen.queryByText(/^Replying to/u)).toBeNull();
  const place = { detail: 1, clientX: 5, clientY: 5 };
  fireEvent.click(button('Cancel upload'), place);
  // Its cross comes to the same place, and is not meant by a second press.
  fireEvent.click(button('Cancel reply'), place);
  expect(screen.getByText(/^Replying to/u)).toHaveTextContent('Replying to Mara: Which tent?');
  press(button('Send'));
  // The server may have the first one, and takes only the same one again.
  expect(sent()).toEqual(first);
});

it('comes back from an upload that failed, too', async () => {
  await open();
  transfer.mockRejectedValue(new TransferError('busy', { type: 'uploadMedia' }));
  await record();
  press(button('Send'));
  await wait(200);
  expect(screen.getByRole('alert')).toHaveTextContent('The server is busy with other files. Try again in a moment.');
  expect(button('Try again')).toBeVisible();
  press(button('Cancel upload'));
  expect(within(recorder()).getByRole('button', { name: 'Play' })).toBeVisible();
});

it('mutes the call, and says so', async () => {
  const { socket } = await open();
  press(sidebar().getByRole('button', { name: 'Lounge' }));
  socket.ok(grant());
  await wait();
  press(sidebar().getByRole('button', { name: 'general' }));
  await wait();
  audio.mute.mockClear();
  await record();
  expect(audio.mute).toHaveBeenCalledExactlyOnceWith(true);
  expect(screen.getByText('You’re muted in the call.')).toBeVisible();
});
