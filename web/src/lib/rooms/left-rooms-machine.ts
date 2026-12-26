/** A room of yours that is open on the server while no page of yours runs it. */
export interface LeftRoom {
  kind: 'left';
  id: string;
  /** When the server closes it, on the clock of this computer. */
  closesAt: number;
}

/** A room that a page of yours runs. */
interface RunningRoom {
  kind: 'running';
  id: string;
  /** The page that the server let in last. */
  page: string;
  /** When the room ends, however long the page stays. */
  closesAt: number;
}

/**
 * What this browser knows of your rooms. Its tabs share one list.
 *
 *   any                  --ENTERED(page)--> running by that page   the server lets go of the page before
 *   running by this page --LEFT(page)-----> left                   nobody runs it, and the time starts
 *   any                  --OVER-----------> not on the list        it is closed, or the server refuses you
 *   any                  --any event from `closesAt` on--> not on the list
 *
 * The same room can be open in two tabs, but the server knows only the one that it let in last. So
 * only that one can leave the room. When another one goes away nothing changes.
 *
 * The server closes a room by its own clock. This only says how long there is a way back.
 */
export type KnownRoom = RunningRoom | LeftRoom;

export type LeftRoomsEvent =
  | { type: 'ENTERED' | 'LEFT'; id: string; page: string; closesAt: number }
  | { type: 'OVER'; id: string };

export function leftRoomsTransition(rooms: readonly KnownRoom[], event: LeftRoomsEvent, now: number): KnownRoom[] {
  return change(rooms, event).filter(({ closesAt }) => closesAt > now);
}

function change(rooms: readonly KnownRoom[], event: LeftRoomsEvent): readonly KnownRoom[] {
  const others = rooms.filter(({ id }) => id !== event.id);
  switch (event.type) {
    case 'ENTERED':
      return [...others, { kind: 'running', id: event.id, page: event.page, closesAt: event.closesAt }];
    case 'LEFT':
      return rooms.map((room) => room.kind === 'running' && room.id === event.id && room.page === event.page
        ? { kind: 'left', id: event.id, closesAt: event.closesAt } : room);
    case 'OVER':
      return others;
  }
}
