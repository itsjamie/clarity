import { PROTOCOL_VERSION } from '@/config/environment';
import type { ClientMessage } from '@/generated/protocol';
import { storePresenterCredentials } from '@/lib/storage/session-storage';
import { closeLeftRoom, leftRooms, LeftRoomsStore } from './left-rooms';

const KEY = 'clarity:left-rooms';
/** What the browser does in the other tabs. */
const tellTabs = () => window.dispatchEvent(new StorageEvent('storage', { key: KEY, storageArea: localStorage }));
/** A page runs a room, and goes away. */
const leaveFrom = (store: LeftRoomsStore, id: string, closesAt: number) => {
  store.enter(id, 10_000_000);
  store.leave(id, closesAt);
};

beforeEach(() => { vi.useFakeTimers({ now: 1_000 }); });
afterEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  leftRooms.forget('room');
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('left rooms store', () => {
  it('knows them after a reload, and what another tab did meanwhile', () => {
    const [here, elsewhere] = [new LeftRoomsStore(), new LeftRoomsStore()];
    const listener = vi.fn();
    here.subscribe(listener);
    elsewhere.enter('room', 901_000);
    tellTabs();
    expect(here.getSnapshot()).toEqual([]);
    elsewhere.leave('room', 61_000);
    tellTabs();
    expect(here.getSnapshot()).toEqual([{ kind: 'left', id: 'room', closesAt: 61_000 }]);
    expect(listener).toHaveBeenCalledTimes(2);
    expect(new LeftRoomsStore().getSnapshot()).toEqual(here.getSnapshot());
    // Nobody told this tab yet that the other one is back in the room.
    elsewhere.enter('room', 901_000);
    leaveFrom(here, 'other', 31_000);
    expect(new LeftRoomsStore().getSnapshot()).toEqual([{ kind: 'left', id: 'other', closesAt: 31_000 }]);
  });

  it('goes by the tab that the server let in last when a room is open in two', () => {
    const [older, newer] = [new LeftRoomsStore(), new LeftRoomsStore()];
    older.enter('twice', 901_000);
    expect(older.runsElsewhere('twice')).toBe(false);
    newer.enter('twice', 901_000);
    tellTabs();
    expect([older.runsElsewhere('twice'), newer.runsElsewhere('twice')]).toEqual([true, false]);
    // The server still deals with the newer one, so the room is not left.
    older.leave('twice', 61_000);
    tellTabs();
    expect(newer.getSnapshot()).toEqual([]);
    newer.leave('twice', 62_000);
    tellTabs();
    expect(older.getSnapshot()).toEqual([{ kind: 'left', id: 'twice', closesAt: 62_000 }]);
    // The older one goes away long after the time began.
    older.leave('twice', 99_000);
    expect(new LeftRoomsStore().getSnapshot()).toEqual([{ kind: 'left', id: 'twice', closesAt: 62_000 }]);
  });

  it('drops each one when its time is over, without anybody asking', () => {
    const store = new LeftRoomsStore();
    leaveFrom(store, 'soon', 31_500);
    leaveFrom(store, 'later', 901_000);
    vi.advanceTimersByTime(30_499);
    expect(store.getSnapshot()).toHaveLength(2);
    vi.advanceTimersByTime(1);
    expect(store.getSnapshot()).toEqual([{ kind: 'left', id: 'later', closesAt: 901_000 }]);
    // The computer slept through the rest, and its timers with it.
    vi.setSystemTime(2_000_000);
    vi.advanceTimersByTime(1_000);
    expect(store.getSnapshot()).toEqual([]);
    expect(new LeftRoomsStore().getSnapshot()).toEqual([]);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('still knows the way back in this tab when the storage is full', () => {
    // What it held before is still there.
    const store = new LeftRoomsStore({ getItem: () => '[]', setItem: () => { throw new DOMException('full', 'QuotaExceededError'); } });
    leaveFrom(store, 'room', 61_000);
    expect(store.getSnapshot()).toHaveLength(1);
    store.forget('room');
    expect(store.getSnapshot()).toEqual([]);
  });

  it.each(['{nonsense', '{}', 'null', '[1, null, {"kind": "left", "id": "room"}, {"kind": "running", "id": "room", "closesAt": 61000}, {"kind": "left", "id": 1, "closesAt": 61000}]'])('makes nothing of %s in the storage', (value) => {
    localStorage.setItem(KEY, value);
    const store = new LeftRoomsStore();
    expect(store.getSnapshot()).toEqual([]);
    expect(store.runsElsewhere('room')).toBe(false);
  });
});

describe('closing a room that was left', () => {
  const room = { kind: 'left', id: 'room', closesAt: 61_000 } as const;
  const secrets = () => [localStorage, sessionStorage].flatMap((storage) => Object.keys(storage)).filter((key) => key.startsWith('clarity:room:'));

  beforeEach(() => {
    RoomSocket.all.length = 0;
    vi.stubGlobal('WebSocket', RoomSocket);
    storePresenterCredentials('room', { presenterSecret: 'secret', viewerUrl: 'invite' }, 3_600);
    leaveFrom(leftRooms, 'room', 61_000);
  });

  it('proves whose room it is, closes it and forgets its secrets', () => {
    closeLeftRoom(room);
    expect(leftRooms.getSnapshot()).toEqual([]);
    const [socket] = RoomSocket.all;
    socket!.open();
    expect(socket!.sent).toEqual([expect.objectContaining({ type: 'auth:presenter', roomId: 'room', presenterSecret: 'secret' })]);
    socket!.letIn();
    expect(socket!.sent.at(-1)).toMatchObject({ type: 'room:close' });
    expect(socket!.readyState).toBe(RoomSocket.CLOSED);
    expect(secrets()).toEqual([]);
    vi.advanceTimersByTime(120_000);
    expect(RoomSocket.all).toHaveLength(1);
  });

  it('tries again while the server is away, and gives up when the room is closed anyway', () => {
    closeLeftRoom(room);
    RoomSocket.all[0]!.close();
    vi.advanceTimersByTime(1_000);
    expect(RoomSocket.all).toHaveLength(2);
    RoomSocket.all[1]!.close();
    vi.advanceTimersByTime(120_000);
    const tried = RoomSocket.all.length;
    vi.advanceTimersByTime(120_000);
    expect(RoomSocket.all).toHaveLength(tried);
  });

  it('tries for as long as a server that waits longer keeps the room', () => {
    closeLeftRoom({ ...room, closesAt: 301_000 });
    vi.advanceTimersByTime(299_000);
    RoomSocket.all.at(-1)!.open();
    RoomSocket.all.at(-1)!.letIn();
    expect(RoomSocket.all.at(-1)!.sent.at(-1)).toMatchObject({ type: 'room:close' });
  });

  it('asks nobody once its secrets are gone, because it was closed elsewhere', () => {
    localStorage.clear();
    sessionStorage.clear();
    closeLeftRoom(room);
    expect(RoomSocket.all).toEqual([]);
    expect(leftRooms.getSnapshot()).toEqual([]);
  });
});

/** The signaling server, as far as closing a room needs it. */
class RoomSocket extends EventTarget {
  static readonly OPEN = 1;
  static readonly CLOSED = 3;
  static readonly all: RoomSocket[] = [];

  public readyState = 0;
  public readonly sent: ClientMessage[] = [];

  public constructor() {
    super();
    RoomSocket.all.push(this);
  }

  public open(): void {
    this.readyState = RoomSocket.OPEN;
    this.dispatchEvent(new Event('open'));
  }

  public send(data: string): void {
    this.sent.push(JSON.parse(data) as ClientMessage);
  }

  public close(): void {
    this.readyState = RoomSocket.CLOSED;
    this.dispatchEvent(new Event('close'));
  }

  public letIn(): void {
    const at = '2026-01-01T00:00:00Z';
    this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify({
      type: 'auth:succeeded', protocolVersion: PROTOCOL_VERSION, requestId: 'auth', serverTimestamp: at, roomId: 'room', peerId: 'presenter', role: 'presenter',
      resumeToken: 'token', resumeExpiresAt: at, iceConfiguration: { expiresAt: at, iceServers: [] },
      snapshot: {
        roomId: 'room', lifecycle: 'open', sharingState: 'idle', accessPolicy: 'public', maximumViewers: 4, expiresAt: at, expiresInSeconds: 3_600,
        presenterConnected: true, pendingViewers: [], approvedViewers: [],
      },
    }) }));
  }
}
