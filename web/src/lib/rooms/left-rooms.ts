import { PROTOCOL_VERSION, signalingUrl } from '@/config/environment';
import type { ExternalStateStore } from '@/hooks/use-session-state';
import { SignalingClient } from '@/lib/signaling/signaling-client';
import { browserStorage } from '@/lib/storage/browser-storage';
import { onOtherTab } from '@/lib/storage/other-tabs';
import { clearPresenterCredentials, loadPresenterCredentials } from '@/lib/storage/session-storage';
import { leftRoomsTransition, type KnownRoom, type LeftRoom, type LeftRoomsEvent } from './left-rooms-machine';

const LEFT_ROOMS_KEY = 'clarity:left-rooms';

/** The rooms you left without closing them, the same in every tab; see `left-rooms-machine`. */
export class LeftRoomsStore implements ExternalStateStore<readonly LeftRoom[]> {
  readonly #listeners = new Set<() => void>();
  readonly #storage: Pick<Storage, 'getItem' | 'setItem'>;
  /** Tells this page from the ones in other tabs, and from itself before a reload. */
  readonly #page = crypto.randomUUID();
  #rooms: readonly KnownRoom[] = [];
  #left: readonly LeftRoom[] = [];
  /** Not while the storage is full. Then this tab goes by what it knows itself. */
  #shared = true;
  #timer: number | undefined;

  public constructor(storage: Pick<Storage, 'getItem' | 'setItem'> = browserStorage('localStorage')) {
    this.#storage = storage;
    this.#show(loadRooms(storage));
    onOtherTab(storage, LEFT_ROOMS_KEY, () => this.#show(loadRooms(storage)));
  }

  public getSnapshot = (): readonly LeftRoom[] => this.#left;

  public subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** The server let this page into the room, which ends at that time. */
  public enter(id: string, closesAt: number): void {
    this.#dispatch({ type: 'ENTERED', id, page: this.#page, closesAt });
  }

  /** This page goes away, and the server closes the room at that time unless another one runs it. */
  public leave(id: string, closesAt: number): void {
    this.#dispatch({ type: 'LEFT', id, page: this.#page, closesAt });
  }

  /** Nobody can run the room any more. */
  public forget(id: string): void {
    this.#dispatch({ type: 'OVER', id });
  }

  /** Whether the server let in another page after this one. */
  public runsElsewhere(id: string): boolean {
    return this.#rooms.some((room) => room.kind === 'running' && room.id === id && room.page !== this.#page);
  }

  #dispatch(event: LeftRoomsEvent): void {
    // What another tab wrote a moment ago may not have been told yet, so every change starts with that.
    const known = this.#shared ? loadRooms(this.#storage) : this.#rooms;
    const rooms = leftRoomsTransition(known, event, Date.now());
    try {
      this.#storage.setItem(LEFT_ROOMS_KEY, JSON.stringify(rooms));
      this.#shared = true;
    } catch {
      this.#shared = false;
    }
    this.#show(rooms);
  }

  #show(rooms: readonly KnownRoom[]): void {
    const now = Date.now();
    this.#rooms = rooms;
    this.#left = rooms.filter((room) => room.kind === 'left').filter(({ closesAt }) => closesAt > now);
    window.clearTimeout(this.#timer);
    if (this.#left.length > 0) {
      // A timer stands still while the computer sleeps, so this looks at the clock every second.
      const next = Math.min(1_000, ...this.#left.map(({ closesAt }) => closesAt - now));
      this.#timer = window.setTimeout(() => this.#show(rooms), next);
    }
    this.#listeners.forEach((listener) => listener());
  }
}

export const leftRooms = new LeftRoomsStore();

/** Closes a room that you left. While the server can't be reached this goes on trying, until the
 *  server has closed the room itself. */
export function closeLeftRoom({ id: roomId, closesAt }: LeftRoom): void {
  const credentials = loadPresenterCredentials(roomId);
  leftRooms.forget(roomId);
  if (!credentials) return;
  const request = { protocolVersion: PROTOCOL_VERSION, requestId: crypto.randomUUID() };
  const signaling = new SignalingClient({
    url: signalingUrl(),
    roomId,
    role: 'presenter',
    authentication: { type: 'auth:presenter', ...request, roomId, presenterSecret: credentials.presenterSecret },
    onMessage: (message) => {
      if (message.type !== 'auth:succeeded') return;
      signaling.send({ type: 'room:close', ...request });
      signaling.disconnect(false);
      clearPresenterCredentials(roomId);
    },
    onStateChange: () => {},
    onDeadline: () => { if (Date.now() < closesAt) signaling.connect(); },
  });
  signaling.connect();
}

function loadRooms(storage: Pick<Storage, 'getItem'>): KnownRoom[] {
  try {
    const rooms: unknown = JSON.parse(storage.getItem(LEFT_ROOMS_KEY) ?? '[]');
    return Array.isArray(rooms) ? rooms.filter(isKnownRoom) : [];
  } catch {
    return [];
  }
}

function isKnownRoom(value: unknown): value is KnownRoom {
  if (typeof value !== 'object' || value === null) return false;
  const room = value as KnownRoom;
  return (
    (room.kind === 'left' || (room.kind === 'running' && typeof room.page === 'string')) &&
    typeof room.id === 'string' &&
    typeof room.closesAt === 'number'
  );
}
