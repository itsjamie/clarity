import type { FriendPresence, PresenceServerMessage } from '@/generated/protocol';
import type { IdentityState } from '@/lib/identity/identity-machine';
import { contactsStore, ensurePresenceStarted, identityStore, presenceStore } from './presence-service';

const [mara, dan] = ['clr-JOYG-7DSO', 'clr-RQGM-C6QE'];

/** The connection that the module opens. */
class Socket extends EventTarget {
  public static last: Socket;
  public static readonly OPEN = 1;
  public readyState = 1;
  public readonly sent: { type: string; codes?: string[]; name?: string }[] = [];

  public constructor() {
    super();
    Socket.last = this;
  }
  public send(message: string): void { this.sent.push(JSON.parse(message) as Socket['sent'][number]); }
  public close(): void { this.readyState = 3; }
  public receive(message: Partial<PresenceServerMessage>): void {
    this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) }));
  }
  /** What friends were told about this person, one time after the other. */
  public get told() { return this.sent.filter(({ type }) => type === 'presence:subscribe').map(({ codes, name }) => [codes?.length, name]); }
}

const friend = (more: Partial<FriendPresence>): FriendPresence => ({ code: mara, online: true, hosting: null, lastSeenSecondsAgo: null, ...more });

describe('presence of the whole app', () => {
  let identity: IdentityState;
  let changed: () => void = () => undefined;

  beforeAll(async () => {
    vi.stubGlobal('WebSocket', Socket);
    identity = { status: 'ready', friendCode: 'clr-SELF-CODE', publicKeyBase64: 'cHVibGlj', createdAt: 1, displayName: ' Jamie\u200b  S ', nameExplained: true, deviceLabel: 'Laptop' };
    vi.spyOn(identityStore, 'load').mockResolvedValue();
    vi.spyOn(identityStore, 'getSnapshot').mockImplementation(() => identity);
    vi.spyOn(identityStore, 'subscribe').mockImplementation((listener) => { changed = listener; return () => undefined; });
    ensurePresenceStarted();
    await Promise.resolve();
  });
  afterAll(() => {
    contactsStore.remove(mara);
    contactsStore.remove(dan);
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('tells friends the name you chose, and a new one at once', () => {
    Socket.last.receive({ type: 'presence:ready', code: 'clr-SELF-CODE' });
    // Only the part that can be shared.
    expect(Socket.last.told).toEqual([[0, 'Jamie S']]);
    contactsStore.add(mara, '', null);
    expect(Socket.last.told.at(-1)).toEqual([1, 'Jamie S']);
    identity = { ...identity, displayName: 'Jay' };
    changed();
    expect(Socket.last.told.at(-1)).toEqual([1, 'Jay']);
    identity = { ...identity, deviceLabel: 'Desk' };
    changed();
    expect(Socket.last.told).toHaveLength(3);
  });

  it('takes a sighting for the answer to a request, and keeps the name that comes with it', () => {
    const known = () => contactsStore.getSnapshot().contacts;
    expect(known()).toMatchObject([{ code: mara, confirmed: false }]);
    // Somebody with an older app has no name to tell.
    Socket.last.receive({ type: 'presence:snapshot', friends: [friend({})] });
    expect(known()).toMatchObject([{ confirmed: true }]);
    expect(known()[0]!.sharedName).toBeUndefined();
    Socket.last.receive({ type: 'presence:update', friend: friend({ name: 'Mara' }) });
    expect(known()).toMatchObject([{ sharedName: 'Mara' }]);
    // An answer without a name says nothing about it. An empty one does.
    Socket.last.receive({ type: 'presence:update', friend: friend({ online: false }) });
    expect(known()).toMatchObject([{ sharedName: 'Mara' }]);
    Socket.last.receive({ type: 'presence:update', friend: friend({ name: '' }) });
    expect(known()[0]!.sharedName).toBeUndefined();
    expect(presenceStore.getSnapshot().friends).toHaveLength(1);
  });

  it('knows which friend request still waits for a connection', () => {
    vi.useFakeTimers();
    onTestFinished(() => { vi.useRealTimers(); });
    const waits = () => contactsStore.getSnapshot().contacts.find(({ code }) => code === dan)?.unsent ?? false;
    const lose = () => Socket.last.dispatchEvent(new Event('close'));
    const connect = () => {
      vi.advanceTimersByTime(20_000);
      Socket.last.receive({ type: 'presence:ready', code: 'clr-SELF-CODE' });
    };
    // With one, it is out at once.
    contactsStore.add(dan, '', null);
    expect(Socket.last.told.at(-1)).toEqual([2, 'Jay']);
    expect(waits()).toBe(false);
    lose();
    expect(waits()).toBe(false);
    contactsStore.remove(dan);
    contactsStore.add(dan, '', null);
    expect(waits()).toBe(true);
    connect();
    expect(Socket.last.told).toEqual([[2, 'Jay']]);
    expect(waits()).toBe(false);
  });
});
