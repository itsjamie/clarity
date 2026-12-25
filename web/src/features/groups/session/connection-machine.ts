import type { GroupError, GroupSnapshot } from '@/generated/protocol';

/** The last roster that the server confirmed for this account. */
export interface Roster { groups: GroupSnapshot[]; canCreateGroup?: boolean; links?: boolean }

type Failure = GroupError | 'connection' | 'accessChanged' | 'disabled';

/**
 * The link to the group server across sockets. The groups machine describes one
 * socket, and this one decides what follows it and what stays on screen.
 *
 * Closed is the start and where the app rests outside the shell. Open enters
 * connecting, or reconnecting when a roster is still known. A confirmed roster
 * enters online, where the groups machine holds the current one. Losing the
 * transport counts an attempt and dials again by itself: from online that is
 * reconnecting, which keeps the last roster on screen until the next one.
 * Denied means that the server closed the socket over access. The roster goes
 * at once, and one more attempt finds out what is left. A second denial before
 * any roster ends in failed. Refused lists, replies that make no sense and a
 * server without groups end in failed too, because trying again by itself
 * cannot help. Only open leaves failed. The user asks for that, and the client
 * does once a server without groups has them. Close keeps the last roster for a
 * quick return and forgets everything else. No terminal state.
 */
export type Connection =
  | { kind: 'closed'; last?: Roster }
  | { kind: 'connecting'; attempt: number; denied: boolean }
  | { kind: 'online' }
  | { kind: 'reconnecting'; attempt: number; last: Roster }
  | { kind: 'failed'; error: Failure };

/** The server answered that groups are not turned on. Nothing went wrong. */
export const lacksGroups = (connection: Connection) => connection.kind === 'failed' && connection.error === 'disabled';

/** This device may not use the account any more. Only another code helps. */
export const lostAccess = (connection: Connection) =>
  connection.kind === 'failed' && (connection.error === 'forbidden' || connection.error === 'accessChanged');

export type ConnectionEvent =
  | { kind: 'open' }
  | { kind: 'confirmed' }
  | { kind: 'lost' | 'closed'; roster?: Roster }
  | { kind: 'denied' }
  | { kind: 'failed'; error: Failure };

export function connectionTransition(state: Connection, event: ConnectionEvent): Connection {
  switch (event.kind) {
    case 'open':
      if (state.kind !== 'closed' && state.kind !== 'failed') return state;
      return state.kind === 'closed' && state.last ? { kind: 'reconnecting', attempt: 0, last: state.last }
        : { kind: 'connecting', attempt: 0, denied: false };
    case 'confirmed':
      return state.kind === 'connecting' || state.kind === 'reconnecting' ? { kind: 'online' } : state;
    case 'lost':
      if (state.kind === 'connecting' || state.kind === 'reconnecting') return { ...state, attempt: state.attempt + 1 };
      if (state.kind !== 'online') return state;
      return event.roster ? { kind: 'reconnecting', attempt: 0, last: event.roster } : { kind: 'connecting', attempt: 0, denied: false };
    case 'denied':
      if (state.kind === 'closed' || state.kind === 'failed') return state;
      return state.kind === 'connecting' && state.denied ? { kind: 'failed', error: 'accessChanged' }
        : { kind: 'connecting', attempt: 0, denied: true };
    case 'failed':
      return state.kind === 'closed' ? state : { kind: 'failed', error: event.error };
    case 'closed': {
      const last = event.roster ?? ('last' in state ? state.last : undefined);
      return last ? { kind: 'closed', last } : { kind: 'closed' };
    }
  }
}

/** The roster to show when the current socket has not confirmed one. */
export function lastRoster(connection: Connection): Roster | undefined {
  return connection.kind === 'reconnecting' || connection.kind === 'closed' ? connection.last : undefined;
}
