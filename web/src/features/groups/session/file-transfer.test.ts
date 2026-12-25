import { PROTOCOL_VERSION } from '@/config/environment';
import type { FileAction, FileResponse } from '@/generated/protocol';
import type { Intent } from './file-machine';
import { transferFile } from './file-transfer';

const identity = { publicKey: 'key', code: 'clr-AAAA-BBBB', sign: () => Promise.resolve(new Uint8Array([1])) };
const upload: FileAction = {
  type: 'uploadMedia', nonce: 'n', body: 'Video (0:01)', kind: 'video', name: 'trip.mp4', size: 4097, milliseconds: 1000, poster: 5000,
};
const fetch: FileAction = { type: 'fetch', messageId: 'm', preview: false };
const spoken: Intent = { kind: 'download', format: 'voice', name: 'voice-message.webm', size: 5000 };

/** One transfer, up to the moment that the server answers its request. What it
 * is given stays there until a test lets it leave. */
class Socket {
  static last: Socket;
  readonly sent: string[] = [];
  readonly pieces: Uint8Array[] = [];
  bufferedAmount = 0;
  onmessage?: (event: { data: unknown }) => void;
  onclose?: () => void;
  close = vi.fn();
  constructor(readonly url: string) { Socket.last = this; }
  send(frame: string | Uint8Array) {
    if (typeof frame === 'string') return void this.sent.push(frame);
    this.pieces.push(frame);
    this.bufferedAmount += frame.length;
  }
  async say(frame: unknown) {
    this.onmessage?.({ data: frame instanceof ArrayBuffer ? frame : JSON.stringify(frame) });
    for (let i = 0; i < 5; i++) await Promise.resolve();
  }
  answer(reply: FileResponse) { return this.say(reply); }
}

async function begin(action: FileAction, intent: Intent, parts?: Blob[], progress?: (share: number) => void) {
  const cancel = new AbortController();
  const outcome = transferFile(identity, { groupId: 'g', channelId: 't', action }, intent, cancel.signal, parts, progress);
  outcome.catch(() => undefined);
  const socket = Socket.last;
  await socket.say({ type: 'presence:challenge', protocolVersion: PROTOCOL_VERSION, nonce: 'nonce' });
  await socket.say({ type: 'presence:ready', protocolVersion: PROTOCOL_VERSION, code: identity.code });
  expect(JSON.parse(socket.sent.at(-1)!)).toMatchObject({ action });
  return { socket, outcome, cancel };
}

/** An upload whose first `count` pieces wait in the browser. */
async function sending(count: number, parts: Blob[], progress?: (share: number) => void) {
  const begun = await begin(upload, { kind: 'upload', nonce: 'n' }, parts, progress);
  await begun.socket.answer({ type: 'ready' });
  await vi.waitFor(() => expect(begun.socket.pieces).toHaveLength(count));
  return begun;
}

/** A message that arrives at once. */
class Channel {
  static open = 0;
  readonly port1 = { onmessage: () => {}, close: () => { Channel.open--; } };
  readonly port2 = { postMessage: () => this.port1.onmessage() };
  constructor() { Channel.open++; }
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal('WebSocket', Socket);
  vi.stubGlobal('MessageChannel', Channel);
  Channel.open = 0;
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('sends the still and the video each in pieces from its own start, and tells how much has left', async () => {
  let heard: number | undefined;
  const { socket, outcome } = await sending(3, [new Blob(['s'.repeat(5000)]), new Blob(['v'.repeat(4097)])], share => { heard = share; });
  vi.advanceTimersByTime(200);
  expect(heard).toBe(0);
  socket.bufferedAmount = 0;
  vi.advanceTimersByTime(200);
  expect(heard).toBe(9096 / 9097);
  expect(socket.pieces.map(({ length }) => length)).toEqual([4096, 904, 4096, 1]);
  expect(socket.pieces.map(([first]) => String.fromCharCode(first!))).toEqual(['s', 's', 'v', 'v']);
  socket.bufferedAmount = 0;
  vi.advanceTimersByTime(200);
  expect(heard).toBe(1);
  heard = undefined;
  await socket.answer({ type: 'stored', nonce: 'n' });
  await expect(outcome).resolves.toBeInstanceOf(Blob);
  expect(socket.close).toHaveBeenCalled();
  vi.advanceTimersByTime(1000);
  expect(heard).toBeUndefined();
  expect(Channel.open).toBe(0);
});

it('leaves nothing with the server when someone cancels while the file is on its way', async () => {
  const { socket, outcome, cancel } = await sending(2, [new Blob(['v'.repeat(9000)])]);
  vi.advanceTimersByTime(1000);
  socket.bufferedAmount = 100;
  vi.advanceTimersByTime(200);
  cancel.abort();
  await expect(outcome).rejects.toMatchObject({ code: 'unavailable' });
  socket.bufferedAmount = 0;
  vi.advanceTimersByTime(60_000);
  expect(socket.pieces).toHaveLength(2);
});

it('gives up when nothing moves anymore, but waits for the answer to a whole file', async () => {
  const film = await begin(fetch, spoken);
  await film.socket.answer({ type: 'media', kind: 'voice', name: 'voice-message.webm', size: 5000 });
  vi.advanceTimersByTime(20_000);
  await film.socket.say(new ArrayBuffer(4096));
  vi.advanceTimersByTime(20_000);
  expect(film.socket.close).not.toHaveBeenCalled();
  vi.advanceTimersByTime(10_000);
  await expect(film.outcome).rejects.toThrow('The transfer was interrupted. Try again.');

  const stuck = await sending(2, [new Blob(['v'.repeat(9000)])]);
  vi.advanceTimersByTime(30_000);
  await expect(stuck.outcome).rejects.toMatchObject({ code: 'unavailable' });

  const whole = await sending(2, [new Blob(['v'.repeat(9000)])]);
  whole.socket.bufferedAmount = 0;
  vi.advanceTimersByTime(200);
  whole.socket.bufferedAmount = 0;
  vi.advanceTimersByTime(60_000);
  expect(whole.socket.close).not.toHaveBeenCalled();
});

it('says why the server does not take a voice message or a video, also in the middle of it', async () => {
  const { socket, outcome } = await begin(upload, { kind: 'upload', nonce: 'n' }, [new Blob(['v'.repeat(4097)])]);
  await socket.answer({ type: 'ready' });
  await socket.answer({ type: 'error', error: 'accountFull' });
  await expect(outcome).rejects.toMatchObject({ code: 'accountFull', message: expect.stringMatching(/^Your space for voice messages and videos is full/u) as string });
  const other = await begin(upload, { kind: 'upload', nonce: 'n' }, [new Blob(['v'])]);
  await other.socket.answer({ type: 'error', error: 'conflict' });
  await expect(other.outcome).rejects.toThrow('The original upload changed');
});

it('hands a voice message to a player as sound, and tells how much of it is here', async () => {
  const heard: number[] = [];
  const { socket, outcome } = await begin(fetch, spoken, undefined, share => heard.push(share));
  await socket.answer({ type: 'media', kind: 'voice', name: 'voice-message.webm', size: 5000 });
  await socket.say(new ArrayBuffer(4096));
  expect(heard).toEqual([4096 / 5000]);
  await socket.say(new ArrayBuffer(904));
  await expect(outcome).resolves.toMatchObject({ type: 'audio/webm', size: 5000 });
});

it('sends nothing more once it is over', async () => {
  let read: (bytes: ArrayBuffer) => void = () => undefined;
  const slow = { size: 9000, slice: () => ({ arrayBuffer: () => new Promise(resolve => { read = resolve; }) }) } as unknown as Blob;
  const { socket, outcome, cancel } = await sending(0, [slow]);
  cancel.abort();
  read(new ArrayBuffer(9000));
  await expect(outcome).rejects.toMatchObject({ code: 'unavailable' });
  await vi.advanceTimersByTimeAsync(1000);
  expect(socket.pieces).toHaveLength(0);
});

it('gives a large file more time than a small one, and none after a cancel', async () => {
  const endless = { size: 50_000_000, slice: () => ({ arrayBuffer: () => new Promise(() => undefined) }) } as unknown as Blob;
  const large = await sending(0, [endless]);
  vi.advanceTimersByTime(2_000_000);
  expect(large.socket.close).not.toHaveBeenCalled();
  vi.advanceTimersByTime(200_000);
  await expect(large.outcome).rejects.toMatchObject({ code: 'unavailable' });
  const small = await begin(fetch, spoken);
  small.cancel.abort();
  expect(small.socket.close).toHaveBeenCalled();
  await expect(small.outcome).rejects.toMatchObject({ code: 'unavailable' });
});
