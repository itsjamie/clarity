import { act } from '@testing-library/react';
import { group, GroupsSocket, identity, message, stubServer, text, voice, you } from '@/testing/groups-server';
import type { MediaReport } from './group-media';
import { GroupsClient } from './groups-client';
import type { LocalCommand } from './groups-machine';

const lounge = { groupId: 'g', channelId: 'c' };
const crew = group({ voiceEnabled: true, channels: [text('t', 'general'), voice('c', 'Lounge'), voice('d', 'Games')] });
const grant = (channelId = 'c') => ({ type: 'voiceJoined', token: 'secret-token', groupId: 'g', channelId }) as const;
const general = { groupId: 'g', channelId: 't' };
const history = { type: 'history', ...general };

/** Media that a test connects and breaks. */
function speakers() {
  let tell: (report: MediaReport) => void = () => undefined;
  return {
    start: vi.fn((...[, , update]: [url: string, token: string, update: typeof tell, ice: unknown, back: boolean]) => { tell = update; }),
    refreshIce: vi.fn(() => true), stop: vi.fn(),
    connected: () => tell('connected'), fails: () => tell('failure'), outdated: () => tell('outdated'),
  };
}

type Options = ConstructorParameters<typeof GroupsClient>[0];
const signer = { publicKey: identity.publicKeyBase64, code: you };

function dial(options: Options = {}) {
  const sound = speakers();
  const sign = vi.fn(() => Promise.resolve(new Uint8Array([1])));
  const client = new GroupsClient({ media: sound, ...options });
  client.open({ ...signer, sign });
  return { client, sound, sign, socket: GroupsSocket.last };
}

async function connect(options?: Options) {
  const lab = dial(options);
  await lab.socket.signIn();
  lab.socket.roster(crew);
  return lab;
}

async function call(screenTicket?: string, peerTicket?: string) {
  const lab = await connect();
  void lab.client.join(lounge);
  lab.socket.ok({ ...grant(), screenTicket, peerTicket });
  lab.sound.connected();
  expect(lab.client.call).toEqual({ kind: 'connected', ...lounge });
  return lab;
}

const last = () => GroupsSocket.last;
/** Takes the socket away, the way a network does. */
const cut = (socket: GroupsSocket, code = 1006) => act(() => socket.onclose?.({ code }));
const wait = (ms: number) => act(() => { vi.advanceTimersByTime(ms); });

beforeEach(stubServer);
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('Connection', () => {
  it('proves the identity to this server only, and then asks for the roster', async () => {
    const { client, sign, socket } = dial();
    expect(socket.url).toBe('ws://' + location.host + '/api/v1/groups?watch=roster&archives=1');
    await socket.signIn();
    expect(sign).toHaveBeenCalledWith(new TextEncoder().encode('clarity-identity:v1:groups:' + location.host + ':nonce'));
    expect(socket.sent[0]).toMatchObject({ type: 'presence:hello', publicKey: identity.publicKeyBase64, signature: 'AQ==' });
    expect(socket.sent[1]).toEqual({ requestId: 1, command: { type: 'list' } });
    expect(client.connection).toMatchObject({ kind: 'connecting' });
    socket.roster(crew);
    expect(client.connection).toEqual({ kind: 'online' });
    expect(client.roster?.groups).toEqual([crew]);
  });

  it('acts for another account with the key of this device', async () => {
    const { client, socket } = await connect({ actingFor: 'primary-key' });
    expect(socket.sent[0]).toMatchObject({ publicKey: identity.publicKeyBase64 });
    expect(socket.sent[1]).toEqual({ requestId: 1, command: { type: 'list' }, actingFor: 'primary-key' });
    void client.send({ type: 'leave', groupId: 'g' });
    expect(socket.request).toMatchObject({ actingFor: 'primary-key' });
    // The account no longer lets this device in.
    socket.refuse('forbidden');
    expect(client.connection).toEqual({ kind: 'online' });
    void client.send({ type: 'list' });
    socket.refuse('forbidden');
    expect(client.connection).toEqual({ kind: 'failed', error: 'forbidden' });
    expect(client.roster).toBeUndefined();
  });

  it('never signs for a socket that is gone', async () => {
    vi.useFakeTimers();
    const { client, socket } = dial();
    socket.challenge();
    cut(socket);
    await act(async () => { await vi.advanceTimersByTimeAsync(20_000); });
    expect(socket.sent).toEqual([]);
    expect(last()).not.toBe(socket);
    await last().signIn();
    last().roster(crew);
    expect(client.connection).toEqual({ kind: 'online' });
  });

  it('stops at a reply that makes no sense', async () => {
    const { client, socket } = await connect();
    void client.send({ type: 'list' });
    socket.answer(2, { type: 'ok', reply: { type: 'snapshot', groups: [{} as typeof crew] } });
    expect(client.connection).toEqual({ kind: 'failed', error: 'connection' });
  });

  it('keeps the roster while it dials again, and takes the next one', async () => {
    vi.useFakeTimers();
    const { client, socket } = await connect();
    cut(socket);
    expect(client.connection).toMatchObject({ kind: 'reconnecting' });
    expect(client.roster?.groups).toEqual([crew]);
    wait(10_000);
    const redial = last();
    expect(redial).not.toBe(socket);
    await redial.signIn();
    expect(client.roster?.groups).toEqual([crew]);
    redial.roster(group({ name: 'Renamed' }));
    expect(client.roster?.groups[0]?.name).toBe('Renamed');
  });

  it('gives up on a silent server after fifteen seconds, and dials again', async () => {
    vi.useFakeTimers();
    const { client, socket } = await connect();
    void client.send({ type: 'list' });
    wait(14_000);
    expect(client.connection).toEqual({ kind: 'online' });
    wait(1_000);
    expect(client.connection).toMatchObject({ kind: 'reconnecting' });
    wait(10_000);
    expect(last()).not.toBe(socket);
  });

  it('dials at once when the network or the tab comes back', async () => {
    vi.useFakeTimers();
    const { client, socket } = await connect();
    cut(socket);
    client.wake();
    expect(last()).not.toBe(socket);
    await last().signIn();
    last().roster(crew);
    // Online, it catches up with whatever a throttled tab missed.
    client.wake();
    expect(last().request.command).toEqual({ type: 'list' });
  });

  it('says that the server has no groups when it never answers', async () => {
    const { client, socket } = dial({ supported: () => Promise.resolve(false) });
    cut(socket);
    await act(async () => { await Promise.resolve(); });
    expect(client.connection).toEqual({ kind: 'failed', error: 'disabled' });
  });

  it('connects by itself once the server has groups', async () => {
    vi.useFakeTimers();
    let has = false;
    const supported = vi.fn(() => Promise.resolve(has));
    const { client, socket } = dial({ supported });
    cut(socket);
    const answered = () => act(async () => { await Promise.resolve(); });
    await answered();
    wait(60_000);
    await answered();
    expect(supported).toHaveBeenCalledTimes(2);
    expect(client.connection).toEqual({ kind: 'failed', error: 'disabled' });
    expect(GroupsSocket.all).toHaveLength(1);
    // The tab comes back, and it need not wait for its turn.
    has = true;
    client.wake();
    await answered();
    expect(client.connection).toMatchObject({ kind: 'connecting' });
    await last().signIn();
    last().roster(crew);
    expect(client.connection).toEqual({ kind: 'online' });
    wait(60_000);
    expect(supported).toHaveBeenCalledTimes(3);
  });

  it('stops asking for groups once it closes', async () => {
    vi.useFakeTimers();
    let answer!: (yes: boolean) => void;
    const supported = vi.fn(() => new Promise<boolean>(resolve => { answer = resolve; }));
    const { client, socket } = dial({ supported });
    cut(socket);
    await act(async () => { answer(false); await Promise.resolve(); });
    client.wake();
    client.close();
    await act(async () => { answer(true); await Promise.resolve(); });
    wait(120_000);
    expect(supported).toHaveBeenCalledTimes(2);
    expect(GroupsSocket.all).toHaveLength(1);
  });

  it('forgets every message on closing, and keeps the roster for a quick return', async () => {
    const { client, socket } = await connect();
    client.attend(general);
    socket.page([message('m')]);
    expect(client.chat.kind).toBe('page');
    client.close();
    expect(client.chat).toEqual({ kind: 'closed' });
    expect(client.connection).toMatchObject({ kind: 'closed', last: { groups: [crew] } });
  });
});

describe('Commands', () => {
  it('sends commands one after the other and tells each how it ended', async () => {
    const { client, socket } = await connect();
    const outcomes: string[] = [];
    const tell = (name: string) => (outcome: { kind: string }) => { outcomes.push(name + ' ' + outcome.kind); };
    void client.send({ type: 'rename', groupId: 'g', name: 'One' }).then(tell('first'));
    void client.send({ type: 'rename', groupId: 'g', name: 'Two' }).then(tell('second'));
    expect(socket.commands.filter(command => command.type === 'rename')).toHaveLength(1);
    socket.refuse('conflict');
    expect(socket.request.command).toMatchObject({ name: 'Two' });
    socket.roster(crew);
    await act(async () => { await Promise.resolve(); });
    expect(outcomes).toEqual(['first refused', 'second done']);
  });

  it('does not claim that a command failed when only its reply was lost', async () => {
    const { client, socket } = await connect();
    const sent = client.send({ type: 'rename', groupId: 'g', name: 'One' });
    const held = client.send({ type: 'rename', groupId: 'g', name: 'Two' });
    cut(socket);
    await expect(sent).resolves.toEqual({ kind: 'unconfirmed' });
    await expect(held).resolves.toEqual({ kind: 'unsent', reason: 'offline' });
    await expect(client.send({ type: 'list' })).resolves.toEqual({ kind: 'unsent', reason: 'offline' });
  });

  it('hears of one command once, however often it is sent', async () => {
    const { client, socket } = await connect();
    const command: LocalCommand = { type: 'rename', groupId: 'g', name: 'One' };
    expect(client.send(command)).toBe(client.send(command));
    expect(socket.commands.filter(item => item.type === 'rename')).toHaveLength(1);
  });

  it('leaves the call before it deletes the channel of that call', async () => {
    const { client, sound, socket } = await call();
    void client.send({ type: 'deleteChannel', groupId: 'g', channelId: 'c' });
    expect(sound.stop).toHaveBeenCalledOnce();
    expect(socket.request.command).toEqual({ type: 'leaveVoice' });
    socket.roster(crew);
    expect(socket.request.command).toMatchObject({ type: 'deleteChannel' });
  });
});

describe('Reading again', () => {
  const counted = (activity?: number, more = {}) => ({ ...crew, channels: [text('t', 'general', { activity, unread: 0, ...more }), ...crew.channels.slice(1)] });
  const reads = (socket: GroupsSocket) => socket.commands.filter(({ type }) => type === 'history').length;
  const page = [message('one'), message('two')];
  const react = { ...general, type: 'react', messageId: 'two', emoji: '🎉', active: true } as const;

  /** A conversation on screen, just read. */
  async function shown(activity?: number, messages = page) {
    vi.useFakeTimers();
    const lab = dial();
    await lab.socket.signIn();
    lab.socket.roster(counted(activity));
    lab.client.attend(general);
    expect(lab.socket.request.command).toEqual(history);
    lab.socket.page(messages, { activity });
    lab.client.look(general, { first: messages[0]!.id, last: messages.at(-1)!.id });
    expect(reads(lab.socket)).toBe(1);
    return lab;
  }

  it('follows the number of the server, and not the clock', async () => {
    const { socket } = await shown(3);
    wait(29_000);
    expect(reads(socket)).toBe(1);
    socket.push(counted(4));
    expect(reads(socket)).toBe(2);
    socket.page(page, { activity: 4 });
    socket.push(counted(4));
    wait(500);
    expect(reads(socket)).toBe(2);
    // A post and a reaction in one roster take one reading.
    socket.push(counted(6, { unread: 1 }));
    expect(reads(socket)).toBe(3);
    socket.page([...page, message('three', { unread: true })], { activity: 6 });
    wait(400);
    expect(reads(socket)).toBe(3);
  });

  it('looks once a minute for what the server does not count', async () => {
    const { socket } = await shown(3);
    wait(30_000);
    expect(socket.request.command).toEqual({ type: 'list' });
    socket.roster(counted(3));
    wait(29_000);
    expect(reads(socket)).toBe(1);
    wait(1_000);
    socket.roster(counted(3));
    expect(reads(socket)).toBe(2);
  });

  it('reads nothing again for a change that it made', async () => {
    const { client, socket } = await shown(3);
    const at = { ...general, messageId: 'two' };
    for (const [index, command] of ([react, { ...at, type: 'editMessage', revision: 0, body: 'New words' }, { ...at, type: 'deleteMessage', revision: 1 }] satisfies LocalCommand[]).entries()) {
      void client.send(command);
      expect(socket.request.command).toEqual(command);
      socket.page(page, { activity: 4 + index });
      socket.push(counted(4 + index));
      wait(1_000);
      expect(reads(socket)).toBe(1);
    }
    // Someone else did something in the same second.
    void client.send({ ...react, active: false });
    socket.page(page, { activity: 7 });
    socket.push(counted(8));
    expect(reads(socket)).toBe(2);
  });

  it('shows what someone does after a press that changed nothing', async () => {
    const { client, socket } = await shown(3);
    // The server had this one already, so it counts nothing.
    void client.send(react);
    socket.page(page, { activity: 3 });
    socket.push(counted(4));
    expect(reads(socket)).toBe(2);
  });

  it('reads once for what changed while a page was on its way', async () => {
    const { socket } = await shown(3);
    socket.push(counted(4));
    socket.push(counted(5));
    expect(reads(socket)).toBe(2);
    // The server tells of a change before it answers what came after it.
    socket.page(page, { activity: 5 });
    wait(1_000);
    expect(reads(socket)).toBe(2);
  });

  it('reads the end for a message that it heard of during another command', async () => {
    const { client, socket } = await shown(3);
    void client.send({ ...react, messageId: 'one', before: 'two' });
    socket.push(counted(4, { unread: 1 }));
    expect(reads(socket)).toBe(1);
    // The reply has only the part with its own message.
    socket.page([message('one')], { activity: 5 });
    expect(socket.request.command).toEqual(history);
    socket.page([...page, message('three', { unread: true })], { activity: 5 });
    socket.push(counted(5, { unread: 1 }));
    wait(1_000);
    expect(reads(socket)).toBe(2);
  });

  it('reads what changed further up while the connection was lost', async () => {
    const many = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, index) => message('m' + (from + index)));
    const { client, socket } = await shown(3, many(41, 70));
    socket.push(counted(4));
    socket.page(many(41, 70), { hasOlder: true, activity: 4 });
    client.older();
    socket.page(many(11, 40), { hasOlder: true, activity: 4 });
    client.look(general, { first: 'm12', last: 'm20' });
    cut(socket);
    client.wake();
    const again = last();
    await again.signIn();
    // The numbers of a new connection have nothing to do with the last ones.
    again.roster(counted(900));
    expect(again.request.command).toEqual(history);
    again.page(many(41, 70), { hasOlder: true, activity: 900 });
    expect(again.request.command).toEqual({ ...history, before: 'm21' });
    again.page(many(11, 20), { hasOlder: true, activity: 900 });
    wait(1_000);
    expect(reads(again)).toBe(2);
  });

  it('reads the conversation again after a reaction in a search', async () => {
    const { client, socket } = await shown(3);
    client.turn({ ...general, type: 'searchMessages', query: 'two' });
    socket.page([message('two')], { activity: 3 });
    void client.send({ ...react, query: 'two' });
    const mine = message('two', { emojiReactions: [{ emoji: '🎉', by: [you] }] });
    socket.page([mine], { activity: 4 });
    // The page that was kept comes back as it was before.
    client.turn({ ...general, type: 'history' });
    client.look(general, { first: 'one', last: 'two' });
    expect(socket.request.command).toEqual(history);
    socket.page([message('one'), mine], { activity: 4 });
    expect(client.chat).toMatchObject({ kind: 'page', page: { messages: [{ id: 'one' }, mine] } });
  });

  it('reads the page again after a write that came too late', async () => {
    const { client, socket } = await shown(3);
    void client.send({ ...general, type: 'editMessage', messageId: 'two', revision: 0, body: 'New words' });
    socket.refuse('conflict');
    expect(reads(socket)).toBe(2);
  });

  it('reads nothing for a tab that nobody looks at, and everything on return', async () => {
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    const { client, socket } = await shown(3);
    for (let activity = 4; activity < 9; activity++) {
      socket.push(counted(activity));
      wait(3_000);
    }
    expect(reads(socket)).toBe(1);
    hidden.mockReturnValue(false);
    client.wake();
    expect(socket.request.command).toEqual({ type: 'list' });
    socket.roster(counted(8));
    expect(reads(socket)).toBe(2);
  });

  it('leaves a busy server alone for five seconds, and then reads the change after all', async () => {
    const { socket } = await shown(3);
    socket.push(counted(4));
    socket.refuse('unavailable');
    socket.push(counted(5));
    wait(4_000);
    expect(reads(socket)).toBe(2);
    wait(2_000);
    expect(reads(socket)).toBe(3);
  });

  it('goes on every five seconds with a server that does not count', async () => {
    const { socket } = await shown();
    wait(4_000);
    expect(reads(socket)).toBe(1);
    wait(1_000);
    expect(reads(socket)).toBe(2);
    socket.page(page);
    wait(5_000);
    expect(reads(socket)).toBe(3);
  });

  it('leaves an archive on screen alone, where nothing changes', async () => {
    vi.useFakeTimers();
    const { client, socket } = dial();
    await socket.signIn();
    const archive = { ...counted(), direct: { state: 'archived' as const, peer: 'CLR-PEER' } };
    socket.roster(archive);
    client.attend(general);
    client.openConversation(general);
    socket.page(page);
    client.look(general, { first: 'one', last: 'two' });
    wait(29_000);
    expect(reads(socket)).toBe(1);
  });
});

describe('Calls', () => {
  it('starts media with the grant, and never keeps the token', async () => {
    const { client, sound } = await call('secret-screen-ticket');
    expect(sound.start).toHaveBeenCalledWith('ws://' + location.host + '/api/v1/voice', 'secret-token', expect.any(Function), undefined, false, { kind: 'screens', ticket: 'secret-screen-ticket' });
    expect(JSON.stringify([client.state, client.call, client.connection])).not.toContain('secret-');
  });

  it('passes only the peer ticket to an updated caller and keeps both tickets out of state', async () => {
    const { client, sound } = await call('secret-screen-ticket', 'secret-peer-ticket');
    expect(sound.start).toHaveBeenCalledWith('ws://' + location.host + '/api/v1/voice', 'secret-token', expect.any(Function), undefined, false, { kind: 'peers', ticket: 'secret-peer-ticket' });
    expect(JSON.stringify([client.state, client.call, client.connection])).not.toContain('secret-');
  });

  it('gives back a grant that came after leaving, and explains a refusal', async () => {
    const { client, sound, socket } = await connect();
    void client.join(lounge);
    client.leaveVoice();
    expect(client.call).toEqual({ kind: 'leaving' });
    socket.ok(grant());
    expect(sound.start).not.toHaveBeenCalled();
    expect(socket.request.command).toEqual({ type: 'leaveVoice' });
    socket.roster(crew);
    expect(client.call).toEqual({ kind: 'none' });
    void client.join(lounge);
    socket.refuse('forbidden');
    expect(client.call).toEqual({ kind: 'failed', reason: 'refused' });
  });

  it.each([['limitReached', 'full'], ['conflict', 'otherDevice'], ['rateLimited', 'tooManyTries'], ['notFound', 'refused']] as const)(
    'explains why a call did not start: %s', async (error, reason) => {
      const { client, socket } = await connect();
      void client.join(lounge);
      socket.refuse(error);
      expect(client.call).toEqual({ kind: 'failed', reason });
    });

  it('does not call it lost when a call never connected', async () => {
    const { client, sound, socket } = await connect();
    void client.join(lounge);
    socket.ok(grant());
    sound.fails();
    socket.roster(crew);
    expect(client.call).toEqual({ kind: 'failed', reason: 'notConnected' });
  });

  it('says that the channel was gone before the call began', async () => {
    const { client, socket } = await connect();
    void client.join(lounge);
    socket.push();
    socket.refuse('forbidden');
    expect(client.call).toEqual({ kind: 'failed', reason: 'refused' });
  });

  it('stops at once when access goes, even while a request is on its way', async () => {
    const { client, sound, socket } = await call();
    void client.send({ type: 'list' });
    const { requestId } = socket.request;
    socket.push();
    expect(sound.stop).toHaveBeenCalledOnce();
    expect(client.call).toEqual({ kind: 'failed', reason: 'removed' });
    expect(socket.request.requestId).toBe(requestId);
    socket.roster(crew);
    expect(socket.request.command).toEqual({ type: 'leaveVoice' });
    socket.roster(crew);
    expect(client.call).toEqual({ kind: 'failed', reason: 'removed' });
    expect(sound.start).toHaveBeenCalledOnce();
  });

  it('stops at once on leaving, and tells the server as soon as the socket is free', async () => {
    const { client, sound, socket } = await call();
    void client.send({ type: 'list' });
    client.leaveVoice();
    expect(sound.stop).toHaveBeenCalledOnce();
    expect(socket.request.command).toEqual({ type: 'list' });
    socket.roster(crew);
    expect(socket.request.command).toEqual({ type: 'leaveVoice' });
  });

  it('still leaves when the roster that frees the socket also ends the recovery', async () => {
    const { client, sound, socket } = await call();
    void client.send({ type: 'list' });
    sound.fails();
    expect(sound.stop).toHaveBeenCalledOnce();
    expect(socket.request.command).toEqual({ type: 'list' });
    socket.roster();
    expect(socket.request.command).toEqual({ type: 'leaveVoice' });
    socket.roster(crew);
    expect(client.call).toEqual({ kind: 'failed', reason: 'removed' });
  });

  it('gives the seat back and tries nothing more when the page lacks the code for calls', async () => {
    const { client, sound, socket } = await connect();
    void client.join(lounge);
    socket.ok(grant());
    vi.useFakeTimers();
    sound.outdated();
    expect(client.call).toEqual({ kind: 'failed', reason: 'outdated' });
    expect(sound.stop).toHaveBeenCalledOnce();
    expect(socket.request.command).toEqual({ type: 'leaveVoice' });
    socket.roster(crew);
    const sent = socket.sent.length;
    wait(60_000);
    expect(socket.sent.slice(sent).filter(item => (item as { command?: { type: string } }).command?.type === 'joinVoice')).toEqual([]);
    expect(client.call).toEqual({ kind: 'failed', reason: 'outdated' });
  });

  it('refuses a grant for a channel that was gone in between', async () => {
    const { client, sound, socket } = await connect();
    void client.join(lounge);
    const { requestId } = socket.request;
    socket.push(group({ voiceEnabled: true, channels: [voice('d', 'Games')] }));
    socket.push(crew);
    socket.answer(requestId, { type: 'ok', reply: grant() });
    expect(sound.start).not.toHaveBeenCalled();
    expect(socket.request.command).toEqual({ type: 'leaveVoice' });
  });

  it('switches channels, and ignores what the last engine still says', async () => {
    const { client, sound, socket } = await call();
    const stale = sound.start.mock.calls[0]![2];
    void client.join({ groupId: 'g', channelId: 'd' });
    expect(sound.stop).toHaveBeenCalledOnce();
    socket.ok(grant('d'));
    sound.connected();
    stale('failure');
    expect(client.call).toEqual({ kind: 'connected', groupId: 'g', channelId: 'd' });
  });

  it('tries a busy channel again without a word, also when the socket is taken at that moment', async () => {
    const { client, sound, socket } = await connect();
    vi.useFakeTimers();
    void client.join(lounge);
    socket.refuse('unavailable');
    expect(client.call.kind).toBe('joining');
    void client.send({ type: 'list' });
    wait(500);
    expect(socket.request.command).toEqual({ type: 'list' });
    socket.roster(crew);
    expect(socket.request.command).toEqual({ type: 'joinVoice', ...lounge });
    socket.ok(grant());
    sound.connected();
    expect(client.call).toEqual({ kind: 'connected', ...lounge });
  });

  it('stops trying a busy channel on leaving, and says so after the last try', async () => {
    const { client, socket } = await connect();
    vi.useFakeTimers();
    void client.join(lounge);
    socket.refuse('unavailable');
    client.leaveVoice();
    const before = socket.sent.length;
    wait(4_000);
    expect(socket.sent).toHaveLength(before);
    void client.join(lounge);
    for (const delay of [500, 1000, 1500]) {
      socket.refuse('unavailable');
      expect(client.call.kind).toBe('joining');
      wait(delay);
    }
    expect(socket.sent).toHaveLength(before + 4);
    socket.refuse('unavailable');
    expect(client.call).toEqual({ kind: 'failed', reason: 'unavailable' });
    wait(4_000);
    expect(socket.sent).toHaveLength(before + 4);
  });

  it('renews relay access by the clock of the server, tries again when that fails, and stops on leaving', async () => {
    const { client, sound, socket } = await connect();
    vi.useFakeTimers();
    const settings = {
      serverTimestamp: '2030-01-01T00:00:00Z',
      ice: { expiresAt: '2030-01-01T00:00:20Z', iceServers: [{ urls: ['turn:relay.test:3478'], username: 'test', credential: 'temporary' }] },
    };
    const renewed = { type: 'voiceRefreshed', ...settings } as const;
    sound.refreshIce.mockReturnValueOnce(false);
    void client.join(lounge);
    socket.ok({ ...grant(), ...settings });
    sound.connected();
    wait(10_000);
    expect(socket.request.command).toEqual({ type: 'refreshVoice' });
    socket.ok(renewed);
    expect(sound.refreshIce).toHaveBeenCalledWith(settings.ice);
    wait(3_000);
    expect(socket.request.command).toEqual({ type: 'refreshVoice' });
    socket.ok(renewed);
    expect(sound.refreshIce).toHaveBeenCalledTimes(2);
    expect(sound.stop).not.toHaveBeenCalled();
    client.leaveVoice();
    socket.roster(crew);
    const before = socket.sent.length;
    wait(12_000);
    expect(socket.sent).toHaveLength(before);
  });
});

describe('Recovering a call', () => {
  it('gets back into a call that broke, muted media and all, with a fresh grant', async () => {
    const { client, sound, socket } = await call();
    vi.useFakeTimers();
    sound.fails();
    expect(client.call).toEqual({ kind: 'reconnecting', ...lounge });
    expect(socket.request.command).toEqual({ type: 'leaveVoice' });
    socket.roster(crew);
    wait(1_500);
    expect(socket.request.command).toEqual({ type: 'list' });
    socket.roster(crew);
    expect(socket.request.command).toEqual({ type: 'joinVoice', ...lounge });
    socket.ok(grant());
    sound.connected();
    expect(client.call).toEqual({ kind: 'connected', ...lounge });
    expect(sound.start).toHaveBeenCalledTimes(2);
    // Media then says that the microphone is closed now, if it was open.
    expect(sound.start.mock.lastCall?.[4]).toBe(true);
  });

  it('says that someone was removed, although the media stops before the roster tells', async () => {
    const { client, sound, socket } = await call();
    sound.fails();
    expect(client.call).toEqual({ kind: 'reconnecting', ...lounge });
    socket.roster(crew);
    socket.push();
    expect(client.call).toEqual({ kind: 'failed', reason: 'removed' });
  });

  it('says so when a recovering call is refused for good', async () => {
    const { client, sound, socket } = await call();
    vi.useFakeTimers();
    sound.fails();
    socket.roster(crew);
    wait(1_500);
    socket.roster(crew);
    expect(socket.request.command).toEqual({ type: 'joinVoice', ...lounge });
    socket.refuse('forbidden');
    expect(client.call).toEqual({ kind: 'failed', reason: 'removed' });
  });

  it('ends when the server turns calls off in the meantime', async () => {
    const { client, sound, socket } = await call();
    vi.useFakeTimers();
    sound.fails();
    socket.roster(crew);
    wait(1_500);
    expect(socket.request.command).toEqual({ type: 'list' });
    const { requestId } = socket.request;
    socket.push({ ...crew, voiceEnabled: false });
    socket.answer(requestId, { type: 'ok', reply: { type: 'snapshot', groups: [crew] } });
    const before = socket.sent.length;
    wait(5_000);
    expect(socket.sent).toHaveLength(before);
    expect(client.call.kind).toBe('failed');
  });

  it('treats an answer about access as final, also after the media went first', async () => {
    const { client, sound, socket } = await call();
    vi.useFakeTimers();
    sound.fails();
    cut(socket, 4003);
    expect(client.roster).toBeUndefined();
    expect(client.call.kind).toBe('failed');
    // One more attempt finds out what is left. A second denial ends it.
    wait(10_000);
    const redial = last();
    expect(redial).not.toBe(socket);
    cut(redial, 4003);
    expect(client.connection).toEqual({ kind: 'failed', error: 'accessChanged' });
    wait(61_000);
    expect(last()).toBe(redial);
    expect(sound.start).toHaveBeenCalledOnce();
  });

  it('waits for the reason when the media stops while the socket is closing', async () => {
    const { client, sound, socket } = await call();
    const before = socket.sent.length;
    // The frame with the reason has arrived, but the browser still closes the socket.
    socket.readyState = GroupsSocket.CLOSING;
    sound.fails();
    expect(sound.stop).toHaveBeenCalledOnce();
    expect(socket.sent).toHaveLength(before);
    cut(socket, 4003);
    expect(client.call.kind).toBe('failed');
    expect(client.roster).toBeUndefined();
  });

  it('goes on when the media stops just before an interrupted socket closes', async () => {
    const { client, sound, socket } = await call();
    vi.useFakeTimers();
    socket.readyState = GroupsSocket.CLOSING;
    sound.fails();
    cut(socket);
    expect(client.call).toEqual({ kind: 'reconnecting', ...lounge });
    wait(1_500);
    expect(last()).not.toBe(socket);
  });

  it('goes on when the server is busy during a redial', async () => {
    const { client, socket } = await call();
    vi.useFakeTimers();
    cut(socket);
    let prior = socket;
    for (const error of ['unavailable', 'rateLimited'] as const) {
      wait(4_000);
      const redial = last();
      expect(redial).not.toBe(prior);
      await redial.signIn();
      expect(redial.request.command).toEqual({ type: 'list' });
      redial.refuse(error);
      expect(client.call).toEqual({ kind: 'reconnecting', ...lounge });
      prior = redial;
    }
    wait(10_000);
    expect(last()).not.toBe(prior);
  });

  it('takes no grant after a minute, also when the computer slept through it', async () => {
    const { client, sound, socket } = await call();
    vi.useFakeTimers();
    sound.fails();
    socket.roster(crew);
    wait(1_500);
    socket.roster(crew);
    expect(socket.request.command).toEqual({ type: 'joinVoice', ...lounge });
    vi.setSystemTime(Date.now() + 61_000);
    socket.ok(grant());
    expect(sound.start).toHaveBeenCalledOnce();
    expect(socket.request.command).toEqual({ type: 'leaveVoice' });
    socket.roster(crew);
    expect(client.call).toEqual({ kind: 'failed', reason: 'lost' });
  });

  it('gives up after a minute of trying, and only the call ends', async () => {
    const { client, sound, socket } = await call();
    vi.useFakeTimers();
    sound.fails();
    socket.roster(crew);
    for (let second = 0; second < 61; second++) {
      wait(1_000);
      if (socket.request.command.type === 'joinVoice') socket.refuse('unavailable');
      else socket.roster(crew);
    }
    expect(client.call).toEqual({ kind: 'failed', reason: 'lost' });
    expect(client.connection).toEqual({ kind: 'online' });
    expect(client.roster?.groups).toEqual([crew]);
  });

  it('ends with the page', async () => {
    const { client, sound } = await call();
    client.close();
    expect(sound.stop).toHaveBeenCalledOnce();
    expect(client.call).toEqual({ kind: 'none' });
  });
});
