import { PROTOCOL_VERSION } from '@/config/environment';
import type { GroupRequest, GroupResult, GroupSnapshot } from '@/generated/protocol';
import { identityStore } from '@/lib/presence/presence-service';
import { GroupsClient } from './groups-client';
import { PAUSE_MS, RETRY_MS } from './profile-machine';

class Socket {
  static OPEN = 1;
  static CLOSING = 2;
  static current: Socket;
  readyState = Socket.OPEN;
  sent: GroupRequest[] = [];
  onmessage?: (event: { data: string }) => void;
  onclose?: () => void;
  constructor() { Socket.current = this; }
  close() { this.readyState = Socket.CLOSING; }
  send(text: string) { this.sent.push(JSON.parse(text) as GroupRequest); }
  receive(frame: unknown) { this.onmessage?.({ data: JSON.stringify(frame) }); }
  reply(result: GroupResult, requestId = this.sent.at(-1)!.requestId) { this.receive({ requestId, result }); }
  /** The shared names so far, with the request that carried each. */
  get names() { return this.sent.flatMap(({ command }) => command.type === 'setProfile' ? [command.name] : []); }
}

const code = 'clr-AAAA-BBBB';
const roster = (name?: string): GroupResult => {
  const members: GroupSnapshot['members'] = [{ code, name, role: 'owner', blocked: false, online: false }];
  const group: GroupSnapshot = { id: 'g', name: 'Friends', members, bans: [], invites: [], showPresence: false,
    channels: [{ id: 't', kind: 'text', name: 'general' }] };
  return { type: 'ok', reply: { type: 'snapshot', groups: [group] } };
};

function connect(client: GroupsClient) {
  client.open({ publicKey: 'key', code, sign: () => Promise.resolve(new Uint8Array([1])) });
  return authenticate();
}

async function authenticate() {
  const socket = Socket.current;
  socket.receive({ type: 'presence:challenge', protocolVersion: PROTOCOL_VERSION, nonce: 'nonce' });
  await vi.advanceTimersByTimeAsync(0);
  socket.sent = [];
  socket.receive({ type: 'presence:ready', protocolVersion: PROTOCOL_VERSION, code });
  return socket;
}

describe('sharing the display name', () => {
  let client: GroupsClient;
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('WebSocket', Socket);
    identityStore.setDisplayName(' Mara \u202e ');
    client = new GroupsClient();
  });
  afterEach(() => {
    client.close();
    vi.useRealTimers();
  });

  it('happens once, after the first roster that shows another name', async () => {
    const socket = await connect(client);
    socket.reply(roster(''));
    expect(socket.sent.at(-1)).toEqual({ requestId: 2, command: { type: 'setProfile', name: 'Mara' } });
    socket.reply(roster('Mara'));
    expect(client.state).toMatchObject({ kind: 'ready', notice: { kind: 'none' } });
    // Someone renamed the account on another device.
    socket.reply(roster('Other'), 0);
    await vi.advanceTimersByTimeAsync(RETRY_MS);
    socket.reply(roster('Other'));
    expect(socket.names).toEqual(['Mara']);
  });

  it('never reaches a server without names', async () => {
    const socket = await connect(client);
    socket.reply(roster());
    identityStore.setDisplayName('Zed');
    await vi.advanceTimersByTimeAsync(PAUSE_MS * 2);
    expect(socket.sent.map(({ command }) => command.type)).toEqual(['list']);
  });

  it('follows a rename in Settings once typing stops', async () => {
    const socket = await connect(client);
    socket.reply(roster('Mara'));
    for (const name of ['Mara K', 'Mara Ko']) {
      identityStore.setDisplayName(name);
      await vi.advanceTimersByTimeAsync(PAUSE_MS - 1);
      expect(socket.names).toEqual([]);
    }
    await vi.advanceTimersByTimeAsync(1);
    expect(socket.names).toEqual(['Mara Ko']);
    // Renamed again before the reply.
    identityStore.setDisplayName('');
    await vi.advanceTimersByTimeAsync(PAUSE_MS);
    socket.reply(roster('Mara Ko'));
    expect(socket.names).toEqual(['Mara Ko']);
    await vi.advanceTimersByTimeAsync(PAUSE_MS);
    expect(socket.names).toEqual(['Mara Ko', '']);
  });

  it('happens from a linked device only after a rename on it', async () => {
    client = new GroupsClient({ actingFor: 'primary' });
    const socket = await connect(client);
    socket.reply(roster('Desktop'));
    await vi.advanceTimersByTimeAsync(PAUSE_MS);
    expect(socket.names).toEqual([]);
    identityStore.setDisplayName('Mara K');
    await vi.advanceTimersByTimeAsync(PAUSE_MS);
    expect(socket.sent.at(-1)).toEqual({ requestId: 2, actingFor: 'primary', command: { type: 'setProfile', name: 'Mara K' } });
  });

  it('stays out of sight and out of the way', async () => {
    const socket = await connect(client);
    socket.reply(roster('Old'));
    expect(client.state).toMatchObject({ kind: 'pending', command: { type: 'setProfile' } });
    // Whatever the user asks for meanwhile is next.
    const renamed = client.send({ type: 'rename', groupId: 'g', name: 'Crew' });
    expect(socket.sent).toHaveLength(2);
    socket.reply({ type: 'error', error: 'invalid' });
    expect(socket.sent.at(-1)).toMatchObject({ requestId: 3, command: { type: 'rename' } });
    expect(client.state).toMatchObject({ kind: 'pending', notice: { kind: 'none' } });
    socket.reply({ type: 'error', error: 'forbidden' });
    expect(await renamed).toEqual({ kind: 'refused', error: 'forbidden' });
    await vi.advanceTimersByTimeAsync(PAUSE_MS);
    expect(socket.names).toEqual(['Mara']);
  });

  it('is finished after a lost connection only if the server did not get it', async () => {
    for (const [known, names] of [['Mara', []], ['Old', ['Mara']]] as const) {
      client = new GroupsClient();
      const first = await connect(client);
      first.reply(roster('Old'));
      expect(first.names).toEqual(['Mara']);
      first.onclose?.();
      await vi.advanceTimersByTimeAsync(100);
      client.wake();
      const second = await authenticate();
      expect(second).not.toBe(first);
      second.reply(roster(known));
      await vi.advanceTimersByTimeAsync(RETRY_MS - 101);
      expect(second.names).toEqual([]);
      await vi.advanceTimersByTimeAsync(1);
      expect(second.names).toEqual(names);
      client.close();
    }
  });

  it('stops with the connection', async () => {
    const socket = await connect(client);
    socket.reply(roster('Mara'));
    identityStore.setDisplayName('Zed');
    client.close();
    const changed = vi.fn();
    client.subscribe(changed);
    identityStore.setDisplayName('Zoe');
    await vi.advanceTimersByTimeAsync(PAUSE_MS * 2);
    expect(changed).not.toHaveBeenCalled();
    expect(socket.names).toEqual([]);
  });
});
