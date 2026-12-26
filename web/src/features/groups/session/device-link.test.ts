import { GroupsSocket, stubServer, you } from '@/testing/groups-server';
import { redeemDeviceLink } from './device-link';

const signer = { publicKey: 'key', code: you, sign: () => Promise.resolve(new Uint8Array([1])) };
const command = { type: 'redeemDeviceLink', code: 'K7QM4RTX9P', name: 'Pixel 9, Chrome' } as const;
const offline = { kind: 'failed', outcome: { kind: 'unsent', reason: 'offline' } };

function start(sign = signer.sign) {
  const ended = redeemDeviceLink({ ...signer, sign }, command);
  const socket = GroupsSocket.linking.at(-1)!;
  const close = vi.spyOn(socket, 'close');
  return { ended, socket, close };
}

beforeEach(() => {
  vi.useFakeTimers();
  stubServer();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it('closes its socket once this device is linked', async () => {
  const { ended, socket, close } = start();
  await socket.signIn();
  socket.roster();
  expect(socket.request).toEqual({ requestId: 2, command });
  expect(close).not.toHaveBeenCalled();
  socket.ok({ type: 'deviceLinked', publicKey: 'primary', name: 'Mara' });
  await expect(ended).resolves.toEqual({ kind: 'linked', publicKey: 'primary', name: 'Mara' });
  expect(close).toHaveBeenCalledOnce();
});

it('waits a while for each answer, and then says how far it got', async () => {
  const silent = start();
  await vi.advanceTimersByTimeAsync(15_000);
  await expect(silent.ended).resolves.toEqual(offline);
  expect(silent.close).toHaveBeenCalled();

  const { ended, socket } = start();
  await vi.advanceTimersByTimeAsync(14_000);
  await socket.signIn();
  await vi.advanceTimersByTimeAsync(14_000);
  socket.roster();
  await vi.advanceTimersByTimeAsync(15_000);
  await expect(ended).resolves.toEqual({ kind: 'failed', outcome: { kind: 'unconfirmed' } });
});

it('gives up on a connection that closes and on frames that make no sense', async () => {
  const closed = start();
  closed.socket.onclose?.();
  await expect(closed.ended).resolves.toEqual(offline);
  for (const frame of ['nonsense', { type: 'presence:challenge', protocolVersion: 1, nonce: 'nonce' }]) {
    const { ended, socket } = start();
    socket.receive(frame);
    await expect(ended).resolves.toEqual(offline);
  }
  const { ended, socket } = start();
  await socket.signIn();
  socket.receive({ requestId: 1, links: true, result: { type: 'ok', reply: { type: 'unheard-of' } } });
  await expect(ended).resolves.toEqual(offline);
  expect(socket.commands).toEqual([{ type: 'list' }]);
});

it('does not trust a server that takes it for someone else', async () => {
  const { ended, socket } = start();
  socket.challenge();
  await vi.advanceTimersByTimeAsync(0);
  socket.receive({ type: 'presence:ready', protocolVersion: 5, code: 'clr-EEEE-FFFF' });
  await expect(ended).resolves.toEqual(offline);
  expect(socket.commands).toEqual([]);
});

it('sends nothing when the connection closes while this browser signs', async () => {
  let sign: (signature: Uint8Array<ArrayBuffer>) => void = () => undefined;
  const { ended, socket } = start(() => new Promise(resolve => { sign = resolve; }));
  socket.challenge();
  socket.readyState = GroupsSocket.CLOSING;
  socket.onclose?.();
  await expect(ended).resolves.toEqual(offline);
  sign(new Uint8Array([1]));
  await vi.advanceTimersByTimeAsync(0);
  expect(socket.sent).toEqual([]);
});
