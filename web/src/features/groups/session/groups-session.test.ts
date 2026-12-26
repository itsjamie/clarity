import { webcrypto } from 'node:crypto';
import type { GroupSnapshot, Media } from '@/generated/protocol';
import { identityStore } from '@/lib/presence/presence-service';
import { dan, direct, group, GroupsSocket, identity, mara, member, message, playProfile, stubServer, text, voice, you } from '@/testing/groups-server';
import { stubSpeakers } from '@/testing/recorder';
import type { Conversation } from './channel-machine';
import { draftOf } from './drafts-machine';
import type { PickEvent } from './file-machine';
import { TransferError } from './file-transfer';
import { GroupsSession } from './groups-session';
import { readVideo } from './read-video';

vi.mock('./read-video');

const at = { groupId: 'g', channelId: 't' };
const crew = group({ channels: [text('t', 'general'), text('n', 'news')], members: [member(you, { role: 'owner' }), member(mara)] });
const primary = btoa('r'.repeat(32));

let leave: () => void;
async function enter(...groups: GroupSnapshot[]) {
  const session = new GroupsSession();
  leave = session.enter();
  await GroupsSocket.last.signIn();
  GroupsSocket.last.roster(...groups);
  return session;
}
/** The server ends the connection, and the next one finds these groups. */
async function reconnect(code: number, ...groups: GroupSnapshot[]) {
  const before = GroupsSocket.last;
  before.onclose?.({ code });
  vi.advanceTimersByTime(10_000);
  expect(GroupsSocket.last).not.toBe(before);
  await GroupsSocket.last.signIn();
  GroupsSocket.last.roster(...groups);
}

beforeEach(() => {
  localStorage.clear();
  vi.stubGlobal('crypto', webcrypto);
  stubServer();
  vi.spyOn(identityStore, 'setDisplayName').mockReturnValue();
});
afterEach(() => {
  leave();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it('remembers only the selected channels after a reload, without joining or opening a private page', async () => {
  const mixed = { ...crew, voiceEnabled: true, channels: [...crew.channels, voice('a', 'Lounge'), voice('b', 'Study')] };
  const other = { ...crew, id: 'other' };
  const session = await enter(mixed, other);
  session.go({ kind: 'conversation', groupId: 'other', channelId: 'n' });
  const target = { groupId: 'g', channelId: 'b' };
  session.join(target);
  session.go({ kind: 'call' });
  expect(session.getSnapshot()).toMatchObject({ atCall: true, places: { place: { kind: 'voice', ...target } } });
  session.go({ kind: 'invitation', code: 'private-link' });
  expect(JSON.stringify(localStorage)).not.toContain('private-link');
  leave();
  await Promise.resolve();
  const later = await enter(mixed, other);
  expect(later.getSnapshot().places).toMatchObject({ place: { kind: 'none' }, visits: {}, recent: [] });
  later.go();
  expect(later.getSnapshot()).toMatchObject({ atCall: false, call: { kind: 'none' }, places: { place: { kind: 'voice', ...target } } });
  expect(GroupsSocket.last.commands).toEqual([{ type: 'list' }]);
  later.go({ kind: 'group', groupId: 'other' });
  expect(later.getSnapshot().places.place).toEqual({ kind: 'conversation', groupId: 'other', channelId: 'n' });
  GroupsSocket.last.push(crew, other);
  later.go({ kind: 'group', groupId: 'g' });
  expect(later.getSnapshot().places.place).toEqual({ kind: 'conversation', ...at });
});

it('stays on the selected voice channel while commands ahead of the join finish', async () => {
  const mixed = { ...crew, voiceEnabled: true, channels: [...crew.channels, voice('a', 'Lounge')] };
  const session = await enter(mixed);
  session.go({ kind: 'conversation', ...at });
  void session.send({ type: 'setProfile', name: 'Mara' });
  void session.send({ type: 'setPresence', groupId: 'g', visible: true, includeVoice: true });
  const target = { groupId: 'g', channelId: 'a' };
  session.join(target);
  session.go({ kind: 'call' });
  const joining = { atCall: true, call: { kind: 'joining', ...target }, places: { place: { kind: 'voice', ...target } } };
  expect(session.getSnapshot()).toMatchObject(joining);
  GroupsSocket.last.roster(mixed);
  expect(GroupsSocket.last.request.command.type).toBe('setPresence');
  expect(session.getSnapshot()).toMatchObject(joining);
  GroupsSocket.last.roster(mixed);
  expect(GroupsSocket.last.request.command).toEqual({ type: 'joinVoice', ...target });
  expect(session.getSnapshot()).toMatchObject(joining);
});

it('isolates channel selections by groups account and keeps working when storage is blocked', async () => {
  const session = await enter(crew);
  session.go({ kind: 'conversation', groupId: 'g', channelId: 'n' });
  session.select('linked', primary);
  await vi.waitFor(() => expect(session.getSnapshot().account.kind).toBe('linked'));
  await GroupsSocket.last.signIn();
  GroupsSocket.last.roster(crew);
  session.go();
  expect(session.getSnapshot().places.place).toEqual({ kind: 'conversation', ...at });
  session.selectOwn();
  await GroupsSocket.last.signIn();
  GroupsSocket.last.roster(crew);
  session.go();
  expect(session.getSnapshot().places.place).toMatchObject({ channelId: 'n' });
  vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => { throw new Error('No storage'); });
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new Error('No storage'); });
  leave();
  await Promise.resolve();
  const blocked = await enter(crew);
  blocked.go();
  expect(blocked.getSnapshot().places.place).toEqual({ kind: 'conversation', ...at });
  blocked.go({ kind: 'conversation', groupId: 'g', channelId: 'n' });
  blocked.go({ kind: 'add' });
  blocked.go({ kind: 'group', groupId: 'g' });
  expect(blocked.getSnapshot().places.place).toEqual({ kind: 'conversation', groupId: 'g', channelId: 'n' });
});

it('starts over once as the account it recovered, with nothing of the last one', async () => {
  const session = await enter(crew);
  session.go({ kind: 'conversation', ...at });
  session.attend(at);
  session.draft(at, { kind: 'input', body: 'mine' });
  void session.send({ type: 'recover', token: 'code' });
  GroupsSocket.last.page([message('1')]);
  GroupsSocket.last.ok({ type: 'recovered', publicKey: primary });
  expect(session.getSnapshot().account).toMatchObject({ kind: 'checking', primary, mode: 'recovered' });
  expect(session.getSnapshot()).toMatchObject({ roster: [], known: false, chat: { kind: 'closed' }, places: { place: { kind: 'none' } } });
  expect(session.getDrafts()).toEqual({});
  expect(localStorage.getItem('clarity:groups:primary:' + identity.publicKeyBase64)).toBe('recovered:' + primary);
  await vi.waitFor(() => expect(session.getSnapshot().account).toMatchObject({ kind: 'recovered', primary }));
  expect(GroupsSocket.all).toHaveLength(2);
  await GroupsSocket.last.signIn();
  expect(GroupsSocket.last.request).toEqual({ requestId: 1, command: { type: 'list' }, actingFor: primary });
});

it('keeps one connection when React leaves and enters again at once, and ends it for good after that', async () => {
  const session = await enter(crew);
  leave();
  leave = session.enter();
  await Promise.resolve();
  expect(GroupsSocket.all).toHaveLength(1);
  expect(session.getSnapshot().connection.kind).toBe('online');
  leave();
  await Promise.resolve();
  expect(GroupsSocket.all).toHaveLength(1);
  expect(session.getSnapshot().connection.kind).toBe('closed');
});

it('has no word about a private list that did not come, but about a change that did not go through', async () => {
  const session = await enter(crew);
  const lost = { kind: 'unconfirmed' } as const;
  session.report({ type: 'listDevices' }, lost);
  session.report({ type: 'listBlocks' }, lost);
  expect(session.getSnapshot().alert).toBeUndefined();
  session.report({ type: 'leave', groupId: 'g' }, lost);
  expect(session.getSnapshot().alert).toMatchObject({ kind: 'failed', command: { type: 'leave' } });
});

it('drops a code for a device that comes when nobody waits for it any more', async () => {
  const session = await enter(crew);
  const command = { type: 'issueDeviceLink' } as const;
  const answered = session.send(command);
  GroupsSocket.last.ok({ type: 'deviceLinkIssued', id: '0f1e', code: 'K7QM4RTX9P', seconds: 600 });
  const outcome = await answered;
  expect(JSON.stringify(session.getSnapshot())).toContain('K7QM4RTX9P');
  session.report(command, outcome);
  expect(JSON.stringify(session.getSnapshot())).not.toContain('K7QM4RTX9P');
});

describe('A message that someone sees arrive', () => {
  const news = (count: number) => ({ ...crew, channels: [text('t', 'general', { unread: count }), text('n', 'news')] });
  const unread = (session: GroupsSession) => session.getSnapshot().roster[0]!.channels[0]!.unread;
  /** Reads the channel, and asks for its messages again after a roster that says so. */
  const answer = (count: number, seen: boolean) => {
    GroupsSocket.last.push(news(count));
    if (GroupsSocket.last.request.command.type === 'history') GroupsSocket.last.page([message('1'), message('2', { unread: !seen })]);
  };

  async function read() {
    vi.useFakeTimers();
    const session = await enter(crew);
    session.go({ kind: 'conversation', ...at });
    session.attend(at);
    GroupsSocket.last.page([message('1')]);
    return session;
  }

  it('is not marked as unread anywhere while the server hears that it was read', async () => {
    vi.spyOn(document, 'hasFocus').mockReturnValue(true);
    const session = await read();
    const marks = new Set<number>();
    session.subscribe(() => marks.add(unread(session) ?? 0));
    answer(1, false);
    void session.send({ type: 'markRead', ...at, through: '2' });
    GroupsSocket.last.page([message('1'), message('2')]);
    answer(0, true);
    vi.advanceTimersByTime(5_000);
    expect([...marks]).toEqual([0]);
  });

  it('is marked after a moment when something kept it from being read', async () => {
    vi.spyOn(document, 'hasFocus').mockReturnValue(true);
    const session = await read();
    answer(1, false);
    vi.advanceTimersByTime(1_000);
    expect(unread(session)).toBe(0);
    vi.advanceTimersByTime(600);
    expect(unread(session)).toBe(1);
  });

  it('is marked at once in a window that nobody looks at, and for someone who reads further up', async () => {
    const focus = vi.spyOn(document, 'hasFocus').mockReturnValue(false);
    const session = await read();
    answer(1, false);
    expect(unread(session)).toBe(1);
    answer(0, true);
    focus.mockReturnValue(true);
    session.remember(at, { messageId: '1', offset: 0 });
    answer(1, false);
    expect(unread(session)).toBe(1);
  });
});

it('sends a voice message with what it answers, and without that once it is gone', async () => {
  const session = await enter(crew);
  const replyTo = { id: 'q', revision: 0 };
  const file = new File(['sound'], 'voice-message.webm');
  const transfer = vi.spyOn(session, 'transfer').mockRejectedValueOnce(new TransferError('notFound', { type: 'uploadMedia' })).mockResolvedValue(new Blob());
  const chosen = () => draftOf(session.getDrafts(), at).file;
  session.draft(at, { kind: 'file', event: { kind: 'select', nonce: 'n', file, media: { kind: 'voice', milliseconds: 12_000, waveform: [4] } } });
  session.upload(at, replyTo);
  expect(chosen()).toMatchObject({ kind: 'sending', replyTo });
  // A second press sends nothing twice.
  session.upload(at, replyTo);
  await vi.waitFor(() => expect(chosen()).toMatchObject({ kind: 'retry', error: 'The message you’re answering changed or is gone. Try again to send this without it.' }));
  session.upload(at);
  await vi.waitFor(() => expect(chosen()).toEqual({ kind: 'sent' }));
  const action = { type: 'uploadMedia', nonce: 'n', kind: 'voice', name: 'voice-message.webm', size: 5, milliseconds: 12_000, waveform: [4], body: 'Voice message (0:12)', poster: 0 };
  expect(transfer.mock.calls).toEqual([
    [{ ...at, action: { ...action, replyTo } }, { kind: 'upload', nonce: 'n' }, expect.any(AbortSignal), [file]],
    [{ ...at, action }, { kind: 'upload', nonce: 'n' }, expect.any(AbortSignal), [file]],
  ]);
});

it('reads a video that someone chose, and refuses one that is too large before that', async () => {
  const session = await enter({ ...crew, media: { size: 1000 } });
  const chosen = () => draftOf(session.getDrafts(), at).file;
  session.choose(at, new File([new Uint8Array(1001)], 'trip.mp4'));
  expect(chosen()).toMatchObject({ kind: 'invalid' });
  expect(readVideo).not.toHaveBeenCalled();
  const file = new File(['film'], 'trip.mp4');
  const video = { file, media: { kind: 'video', milliseconds: 65_000 } } as const;
  vi.mocked(readVideo).mockResolvedValue(video);
  session.choose(at, file);
  expect(chosen()).toMatchObject({ kind: 'reading', file });
  await vi.waitFor(() => expect(chosen()).toMatchObject({ kind: 'chosen', ...video }));
  session.choose(at, new File(['pixels'], 'tent.png'));
  expect(chosen()).toMatchObject({ kind: 'chosen', file: { name: 'tent.png' } });
  expect(readVideo).toHaveBeenCalledTimes(1);
});

it('mutes the call and stops what plays before it records', async () => {
  const session = await enter(crew);
  const mute = vi.fn();
  vi.spyOn(session.media, 'getSnapshot').mockReturnValue({ engine: { mute } } as unknown as ReturnType<typeof session.media.getSnapshot>);
  const video = vi.fn();
  session.playing.begin(video);
  session.record(at);
  expect(mute).toHaveBeenCalledExactlyOnceWith(true);
  expect(video).toHaveBeenCalledOnce();
  expect(draftOf(session.getDrafts(), at).file).toEqual({ kind: 'recording', of: 'voice', nonce: expect.any(String) as string });
});

it('has the browser ask before a page goes with a recording, or with a file on its way', async () => {
  const session = await enter(crew);
  const asks = () => !window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
  const tell = (event: PickEvent) => session.draft(at, { kind: 'file', event });
  const file = new File(['x'], 'plans.txt');
  tell({ kind: 'select', nonce: 'f', file });
  // That one is still on the computer.
  expect(asks()).toBe(false);
  tell({ kind: 'send' });
  expect(asks()).toBe(true);
  tell({ kind: 'sent', nonce: 'f' });
  expect(asks()).toBe(false);
  session.record(at);
  expect(asks()).toBe(true);
  tell({ kind: 'cancel' });
  expect(asks()).toBe(false);
  tell({ kind: 'select', nonce: 'v', file, media: { kind: 'voice', milliseconds: 900, recorded: true } });
  expect(asks()).toBe(true);
  tell({ kind: 'send' });
  tell({ kind: 'error', nonce: 'v', error: 'offline' });
  expect(asks()).toBe(true);
  // Another account starts from nothing.
  session.select('linked', primary);
  expect(asks()).toBe(false);
});

describe('A voice message that someone hears', () => {
  const media = { type: 'available', kind: 'voice', name: 'Voice message.webm', size: 5, milliseconds: 9_000, poster: false, expiresAt: 2_000_000_000 } as const;
  const spoken = (more: Media = media) => message('v', { media: more });
  const other = group({ id: 'o', name: 'Work' });
  const kind = (session: GroupsSession) => session.player.getSnapshot().kind;

  async function listen() {
    stubSpeakers();
    const session = await enter(crew, other);
    const unwatch = session.watch();
    session.go({ kind: 'conversation', ...at });
    session.attend(at);
    GroupsSocket.last.page([message('1'), spoken()]);
    vi.spyOn(session, 'transfer').mockResolvedValue(new Blob(['sound']));
    session.player.press({ id: 'v', milliseconds: 9_000, from: { at, media } });
    await vi.waitFor(() => expect(kind(session)).toBe('playing'));
    return { session, unwatch };
  }

  it('goes on in another channel of the group, and ends with the group', async () => {
    const { session } = await listen();
    expect(session.transfer).toHaveBeenCalledExactlyOnceWith({ ...at, action: { type: 'fetch', messageId: 'v', preview: false } },
      { kind: 'download', format: 'voice', name: 'Voice message.webm', size: 5 }, expect.any(AbortSignal));
    session.go({ kind: 'conversation', groupId: 'g', channelId: 'n' });
    expect(kind(session)).toBe('playing');
    session.go({ kind: 'conversation', groupId: 'o', channelId: 't' });
    expect(kind(session)).toBe('idle');
  });

  it('ends when someone leaves the page of the groups, but not when React enters it again at once', async () => {
    const { session, unwatch } = await listen();
    unwatch();
    const leaveAgain = session.watch();
    await Promise.resolve();
    expect(kind(session)).toBe('playing');
    leaveAgain();
    await Promise.resolve();
    expect(kind(session)).toBe('idle');
  });

  it('ends with the account', async () => {
    const { session } = await listen();
    expect(session.select('linked', primary)).toBe(true);
    expect(kind(session)).toBe('idle');
  });

  it('ends when someone may not read the channel anymore', async () => {
    const { session } = await listen();
    GroupsSocket.last.push({ ...crew, members: [member(you, { role: 'owner' }), member(mara, { blocked: true })] }, other);
    expect(kind(session)).toBe('idle');
  });

  it('ends when it is deleted, and when its file expires', async () => {
    const page = async (...messages: Parameters<GroupsSocket['page']>[0]) => {
      const { session } = await listen();
      session.turn({ type: 'history', ...at });
      GroupsSocket.last.page(messages);
      const now = kind(session);
      leave();
      return now;
    };
    expect(await page(message('1'), spoken(), message('2'))).toBe('playing');
    expect(await page(message('1'), message('2'))).toBe('idle');
    expect(await page(message('1'), spoken({ type: 'expired' }))).toBe('idle');
  });
});

describe('Drafts, after the server ended the connection over access', () => {
  const blocked = group({ id: 'b', members: [member(you), member(dan, { blocked: true })] });
  const dm = direct(mara, 'active');
  const chats = { crew: at, blocked: { groupId: 'b', channelId: 't' }, dm: { groupId: dm.id, channelId: 'messages' } };
  const write = (session: GroupsSession) => Object.entries(chats).forEach(([name, chat]) =>
    session.draft(chat, { kind: 'input', body: 'For ' + name }));
  const written = (session: GroupsSession, chat: Conversation) => draftOf(session.getDrafts(), chat).body;

  it('keeps every draft whose conversation is still the same', async () => {
    const session = await enter(crew, blocked, dm);
    write(session);
    vi.useFakeTimers();
    // Someone removes you from the group whose call you are in.
    await reconnect(4003, blocked, dm);
    expect(written(session, chats.dm)).toBe('For dm');
    expect(written(session, chats.blocked)).toBe('For blocked');
    expect(written(session, chats.crew)).toBe('');
  });

  it('forgets the draft for a group in which someone was blocked meanwhile', async () => {
    const session = await enter(crew, blocked, dm);
    write(session);
    vi.useFakeTimers();
    await reconnect(4003, { ...crew, members: [member(you, { role: 'owner' }), member(mara, { blocked: true })] }, blocked);
    expect(written(session, chats.crew)).toBe('');
    expect(written(session, chats.dm)).toBe('');
    expect(written(session, chats.blocked)).toBe('For blocked');
  });

  it('compares with the last confirmed groups after a failure too', async () => {
    const session = await enter(crew, dm);
    write(session);
    GroupsSocket.last.receive({ nonsense: true });
    await vi.waitFor(() => expect(session.getSnapshot().connection.kind).toBe('failed'));
    session.retry();
    await GroupsSocket.last.signIn();
    GroupsSocket.last.roster(crew, dm);
    expect(written(session, chats.crew)).toBe('For crew');
    expect(written(session, chats.dm)).toBe('For dm');
  });
});

describe('Linking this browser with the code of another device', () => {
  const code = 'K7QM4RTX9P';
  const key = 'clarity:groups:primary:' + identity.publicKeyBase64;
  /** The other socket, up to the answer to the code. */
  async function redeem(session: GroupsSession) {
    const ended = session.send({ type: 'redeemDeviceLink', code });
    await vi.waitFor(() => expect(GroupsSocket.linking).toHaveLength(1));
    const socket = GroupsSocket.linking[0]!;
    await socket.signIn();
    socket.roster();
    return { ended, socket };
  }

  it('changes nothing until the server agrees, and then starts over with those groups', async () => {
    const session = await enter(crew);
    const { ended, socket } = await redeem(session);
    // This browser asks for itself, whatever account it uses right now.
    expect(socket.commands).toEqual([{ type: 'list' }, { type: 'redeemDeviceLink', code, name: identity.deviceLabel }]);
    expect(socket.sent.some(frame => 'actingFor' in (frame as object))).toBe(false);
    expect(session.getSnapshot()).toMatchObject({ account: { kind: 'own' }, connection: { kind: 'online' }, roster: [{ id: 'g' }] });
    socket.ok({ type: 'deviceLinked', publicKey: primary, name: 'Someone else' });
    await expect(ended).resolves.toEqual({ kind: 'done' });
    expect(session.getSnapshot()).toMatchObject({ account: { kind: 'checking', mode: 'linked', primary }, known: false });
    expect(localStorage.getItem(key)).toBe(primary);
    // It has a name already.
    expect(vi.mocked(identityStore.setDisplayName)).not.toHaveBeenCalled();
  });

  it('stays with its own groups when the code does not work', async () => {
    const session = await enter(crew);
    const { ended, socket } = await redeem(session);
    socket.refuse('invalidInvite');
    await expect(ended).resolves.toEqual({ kind: 'refused', error: 'invalidInvite' });
    expect(session.getSnapshot()).toMatchObject({ account: { kind: 'own' }, known: true });
    expect(localStorage.getItem(key)).toBeNull();
  });

  it('gets back into an account that it had lost', async () => {
    localStorage.setItem(key, 'recovered:' + primary);
    const session = new GroupsSession();
    leave = session.enter();
    await vi.waitFor(() => expect(GroupsSocket.all).toHaveLength(1));
    await GroupsSocket.last.signIn();
    GroupsSocket.last.refuse('forbidden');
    expect(session.getSnapshot().connection).toEqual({ kind: 'failed', error: 'forbidden' });
    const { ended, socket } = await redeem(session);
    socket.ok({ type: 'deviceLinked', publicKey: primary });
    await expect(ended).resolves.toEqual({ kind: 'done' });
    expect(session.getSnapshot()).toMatchObject({ account: { kind: 'recovered', primary }, connection: { kind: 'connecting' } });
    expect(localStorage.getItem(key)).toBe('recovered:' + primary);
  });

  it('gives a new browser a profile, with the name of its person', async () => {
    const { create, rename } = playProfile();
    const session = new GroupsSession();
    leave = session.enter();
    const { ended, socket } = await redeem(session);
    expect(create).toHaveBeenCalledExactlyOnceWith();
    expect(rename).not.toHaveBeenCalled();
    socket.ok({ type: 'deviceLinked', publicKey: primary, name: 'Mara' });
    await expect(ended).resolves.toEqual({ kind: 'done' });
    expect(rename).toHaveBeenCalledExactlyOnceWith('Mara');
    expect(session.getSnapshot().account).toMatchObject({ mode: 'linked', primary });
  });

  it('asks nobody for a name whose other device has none', async () => {
    const { rename } = playProfile();
    const session = new GroupsSession();
    leave = session.enter();
    const { ended, socket } = await redeem(session);
    socket.ok({ type: 'deviceLinked', publicKey: primary });
    await expect(ended).resolves.toEqual({ kind: 'done' });
    expect(rename).toHaveBeenCalledExactlyOnceWith('');
  });

  it('says so when a browser cannot keep a profile', async () => {
    playProfile().create.mockRejectedValue(new Error('no storage'));
    const session = new GroupsSession();
    leave = session.enter();
    await expect(session.send({ type: 'redeemDeviceLink', code })).resolves.toEqual({ kind: 'unsent', reason: 'noProfile' });
    expect(GroupsSocket.linking).toHaveLength(0);
  });

  it('does not link a profile that replaced this one meanwhile', async () => {
    const { become } = playProfile(identity);
    const session = await enter(crew);
    const { ended, socket } = await redeem(session);
    become({ publicKeyBase64: 'bmV3', friendCode: mara });
    socket.ok({ type: 'deviceLinked', publicKey: primary });
    await expect(ended).resolves.toEqual({ kind: 'unsent', reason: 'stale' });
    expect(session.getSnapshot().account).toMatchObject({ kind: 'own', publicKey: 'bmV3' });
  });
});
