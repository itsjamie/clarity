import { act } from '@testing-library/react';
import { PROTOCOL_VERSION } from '@/config/environment';
import type { ChannelMessage, DirectConversation, GroupChannel, GroupCommand, GroupError, GroupMember, GroupReply, GroupRequest, GroupResult, GroupSnapshot, InvitationPreview } from '@/generated/protocol';
import { identityStore } from '@/lib/presence/presence-service';

/** This device, and the people it knows. */
export const you = 'clr-AAAA-BBBB';
export const mara = 'clr-CCCC-DDDD';
export const dan = 'clr-EEEE-FFFF';
export const identity = {
  status: 'ready' as const, friendCode: you, publicKeyBase64: 'cHVibGlj',
  displayName: 'Me', deviceLabel: 'Browser', nameExplained: true, createdAt: 1,
};

export const text = (id: string, name: string, more: Partial<GroupChannel> = {}): GroupChannel => ({ id, name, kind: 'text', notificationMode: 'all', ...more });
export const voice = (id: string, name: string): GroupChannel => ({ id, name, kind: 'voice' });
/** Your own row already has your name, so the app has nothing to share. */
export const member = (code: string, more: Partial<GroupMember> = {}): GroupMember => ({
  code, role: 'member', blocked: false, online: false, ...(code === you && { name: identity.displayName }), ...more,
});
/** A group that this device owns. */
export const group = (more: Partial<GroupSnapshot> = {}): GroupSnapshot => ({
  id: 'g', name: 'Weekend crew', channels: [text('t', 'general')], members: [member(you, { role: 'owner' })],
  bans: [], invites: [], showPresence: false, ...more,
});
export const direct = (peer: string, state: DirectConversation['state'], more: Partial<GroupSnapshot> = {}): GroupSnapshot => ({
  id: 'dm-' + peer, name: 'Internal', channels: state === 'active' || state === 'archived' ? [text('messages', 'messages')] : [],
  members: [], bans: [], invites: [], showPresence: false, direct: { peer, state }, ...more,
});
export const message = (id: string, more: Partial<ChannelMessage> = {}): ChannelMessage => ({
  id, author: mara, body: 'Message ' + id, sentAt: 1_790_000_000, revision: 0, reactions: [], ...more,
});

type Reply = (command: GroupCommand) => GroupReply | GroupError | undefined;

/** The groups socket of the app. A test answers what it sends, or gives a
 * `reply` that does. It stands in for `WebSocket`, so other sockets are made
 * too, but only those to the groups are listed. The ones that redeem the code
 * of another device have a list of their own. */
export class GroupsSocket {
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly all: GroupsSocket[] = [];
  static readonly linking: GroupsSocket[] = [];
  static reply?: Reply;
  /** Missing on a server from before there were links. */
  static links: true | undefined = true;
  static get last() { return GroupsSocket.all.at(-1)!; }

  readyState = GroupsSocket.OPEN;
  readonly sent: unknown[] = [];
  onmessage?: (event: { data: string }) => void;
  onclose?: (event?: { code: number }) => void;

  constructor(readonly url: string) {
    const list = url.includes('watch=roster') ? GroupsSocket.all : url.endsWith('/api/v1/groups') ? GroupsSocket.linking : undefined;
    if (!list) return;
    list.push(this);
    if (GroupsSocket.reply) queueMicrotask(() => this.challenge());
  }

  /** How the presence client listens. Its socket stays silent. */
  addEventListener() {}
  close() { this.onclose?.(); }
  send(frame: string) {
    const request = JSON.parse(frame) as GroupRequest | { type: string };
    this.sent.push(request);
    if (!GroupsSocket.reply) return;
    queueMicrotask(() => {
      if (!('command' in request)) return this.receive({ type: 'presence:ready', protocolVersion: PROTOCOL_VERSION, code: you });
      const reply = GroupsSocket.reply?.(request.command);
      if (reply) this.answer(request.requestId, typeof reply === 'string' ? { type: 'error', error: reply } : { type: 'ok', reply });
    });
  }

  receive(frame: unknown) { act(() => this.onmessage?.({ data: JSON.stringify(frame) })); }
  challenge() { this.receive({ type: 'presence:challenge', protocolVersion: PROTOCOL_VERSION, nonce: 'nonce' }); }
  /** Proves the identity, up to the first request for the roster. */
  async signIn() {
    this.challenge();
    await act(async () => { await Promise.resolve(); });
    this.receive({ type: 'presence:ready', protocolVersion: PROTOCOL_VERSION, code: you });
  }

  /** The commands that were sent, oldest first. */
  get commands() { return this.sent.flatMap(frame => 'command' in (frame as object) ? [(frame as GroupRequest).command] : []); }
  /** The last request, which is the one that waits. */
  get request() { return this.sent.at(-1) as GroupRequest; }

  answer(requestId: number, result: GroupResult) { this.receive({ requestId, result, ...(requestId && { links: GroupsSocket.links }) }); }
  ok(reply: GroupReply) { this.answer(this.request.requestId, { type: 'ok', reply }); }
  refuse(error: GroupError) { this.answer(this.request.requestId, { type: 'error', error }); }
  roster(...groups: GroupSnapshot[]) { this.ok({ type: 'snapshot', groups }); }
  /** Something changed for everyone who watches. */
  push(...groups: GroupSnapshot[]) { this.answer(0, { type: 'ok', reply: { type: 'snapshot', groups } }); }
  /** The page that the last request asked for. */
  page(messages: ChannelMessage[], more: { hasOlder?: boolean; ack?: string; activity?: number } = {}) {
    const { groupId, channelId } = this.request.command as { groupId: string; channelId: string };
    this.ok({ type: 'messages', groupId, channelId, messages, hasOlder: false, ...more });
  }
}

/** Puts this device in front of a groups server that the test plays. */
export function stubServer() {
  GroupsSocket.all.length = GroupsSocket.linking.length = 0;
  GroupsSocket.reply = undefined;
  GroupsSocket.links = true;
  vi.stubGlobal('WebSocket', GroupsSocket);
  vi.spyOn(identityStore, 'load').mockResolvedValue();
  vi.spyOn(identityStore, 'getSnapshot').mockReturnValue(identity);
  vi.spyOn(identityStore, 'sign').mockResolvedValue(new Uint8Array([1]));
}

const nobody = { status: 'absent', friendCode: null, publicKeyBase64: null, displayName: null, createdAt: null } as const;

/** Lets a test change the profile of this browser, and whoever shows it hears
 * of that. It begins without one. */
export function playProfile(first: object = nobody) {
  const listeners = new Set<() => void>();
  const become = (next: object) => {
    vi.mocked(identityStore.getSnapshot).mockReturnValue({ ...identity, ...next });
    act(() => listeners.forEach(listener => listener()));
  };
  become(first);
  vi.spyOn(identityStore, 'subscribe').mockImplementation(listener => {
    listeners.add(listener);
    return () => { listeners.delete(listener); };
  });
  return {
    become,
    create: vi.spyOn(identityStore, 'create').mockImplementation(async (displayName = undefined) => {
      await Promise.resolve();
      become({ displayName: displayName ?? null });
    }),
    rename: vi.spyOn(identityStore, 'setDisplayName').mockImplementation(displayName => become({ ...identityStore.getSnapshot(), displayName })),
  };
}

/** The code of an invitation. */
export const invitation = '0123456789abcdef0123456789abcdef';

/** Answers the question where an invitation leads. Without an offer it no
 * longer works. */
export function stubInvitation(offer?: InvitationPreview) {
  const server = vi.fn<typeof fetch>(() => Promise.resolve(offer ? Response.json(offer)
    : Response.json({ protocolVersion: PROTOCOL_VERSION, code: 'invitation_not_found', message: '', requestId: null }, { status: 404 })));
  vi.stubGlobal('fetch', server);
  return server;
}

/** A server that answers by itself, with these groups and messages. The test
 * may change both, and `extra` answers first. */
export function playServer(groups: GroupSnapshot[], pages: Record<string, ChannelMessage[]> = {}, extra?: Reply) {
  const state = { groups, pages };
  GroupsSocket.reply = command => {
    const own = extra?.(command);
    if (own) return own;
    switch (command.type) {
      case 'history': case 'postMessage': case 'markRead': case 'searchMessages': {
        const { channelId, groupId } = command;
        if (command.type === 'postMessage') {
          state.pages = { ...state.pages, [channelId]: [...state.pages[channelId] ?? [], message(command.nonce, { author: you, body: command.body })] };
        }
        return { type: 'messages', groupId, channelId, messages: state.pages[channelId] ?? [], hasOlder: false,
          ...(command.type === 'postMessage' && { ack: command.nonce }) };
      }
      case 'listBlocks': return { type: 'blocks', codes: [] };
      case 'listDevices': return { type: 'devices', publicKeys: [] };
      default: return { type: 'snapshot', groups: state.groups };
    }
  };
  return state;
}
