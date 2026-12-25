import { peerPresence } from '@/features/groups/session/peer-presence';
import type { FriendPresence, GroupSnapshot, HostedRoom } from '@/generated/protocol';
import type { Contact } from '@/lib/identity/contacts-store';

export interface FriendRow {
  code: string;
  name: string;
  /** None while nobody can tell. */
  presence: ReturnType<typeof peerPresence>;
  confirmed: boolean;
  unsent?: boolean;
  pinned: boolean;
  lastSeenSecondsAgo: number | null;
  hosting: HostedRoom | null;
}

/**
 * Joins the local contact list with live presence, one row per contact.
 * `nameOf` decides what to call them and `peerPresence` whether they are here,
 * the same as everywhere else. The order goes by who can be reached: friends
 * with an open room, then those online, then the rest by when they were last
 * seen, and last those who have not answered yet. Pinned friends lead each of
 * these. Friends is undefined while the server tells nothing about them.
 */
export function friendRows(
  contacts: readonly Contact[],
  friends: readonly FriendPresence[] | undefined,
  nameOf: (code: string) => string,
  roster: readonly GroupSnapshot[] = [],
): FriendRow[] {
  const known = new Map(friends?.map((friend) => [friend.code, friend]));
  return contacts
    .map((contact) => {
      const seen = known.get(contact.code);
      return {
        code: contact.code,
        name: nameOf(contact.code),
        presence: peerPresence(contact.code, roster, contacts, friends),
        confirmed: contact.confirmed,
        unsent: contact.unsent,
        pinned: contact.pinned ?? false,
        lastSeenSecondsAgo: seen?.lastSeenSecondsAgo ?? null,
        hosting: seen?.hosting ?? null,
      };
    })
    .sort((a, b) =>
      part(a) - part(b) ||
      Number(b.pinned) - Number(a.pinned) ||
      (a.presence === 'online' ? 0 : seconds(a) - seconds(b)) ||
      a.name.localeCompare(b.name));
}

function part(row: FriendRow) {
  if (!row.confirmed) return 3;
  return row.hosting ? 0 : row.presence === 'online' ? 1 : 2;
}

/** Whoever was never seen comes last. */
function seconds(row: FriendRow) {
  return row.lastSeenSecondsAgo ?? Number.MAX_SAFE_INTEGER;
}

const sharing = { live: 0, paused: 1, idle: 2 } as const;

/** Rooms friends are hosting right now: live first, then paused, then idle. */
export function liveRooms(rows: readonly FriendRow[]): (FriendRow & { hosting: HostedRoom })[] {
  return rows
    .filter((row): row is FriendRow & { hosting: HostedRoom } => row.hosting !== null)
    .sort((a, b) => sharing[a.hosting.sharingState] - sharing[b.hosting.sharingState]);
}

/** "5 here", with whoever hosts the room. */
export function hereWords(room: HostedRoom): string {
  return room.viewerCount + 1 + ' here';
}

/** That someone can be joined, such as "Mara has a room open", and that you can go back to your own. */
export function openWords(rooms: readonly Pick<FriendRow, 'name'>[], yours = false): string | undefined {
  const theirs = rooms.length > 1 ? rooms.length + ' friends have a room open' : rooms[0] && rooms[0].name + ' has a room open';
  return [yours && 'your room is still open', theirs].filter(Boolean).join(', ') || undefined;
}

const doing = { live: 'Sharing', paused: 'Paused', idle: 'Not sharing' } as const;

/** What goes on in a room, such as "Sharing, 5 here". */
export function roomWords(room: HostedRoom): string {
  return doing[room.sharingState] + ', ' + hereWords(room);
}

/** How far your request to someone is. */
export function requestWords({ unsent }: Pick<FriendRow, 'unsent'>): string {
  return unsent ? 'Not sent yet' : 'Waiting for an answer';
}

/** How someone is doing in words, such as "Online" or "Last seen 5m ago". */
export function presenceWords(row: Pick<FriendRow, 'presence' | 'lastSeenSecondsAgo'>): string {
  if (row.presence === 'online') return 'Online';
  if (row.lastSeenSecondsAgo === null) return 'Offline';
  const seen = formatLastSeen(row.lastSeenSecondsAgo);
  return seen === JUST_NOW ? 'Last seen just now' : `Last seen ${seen} ago`;
}

const JUST_NOW = 'just now';

/** How long ago that was, short enough for the end of a row: `just now`, `5m`,
 * `3h`, `2d`. */
export function formatLastSeen(seconds: number): string {
  if (seconds < 60) return JUST_NOW;
  if (seconds < 3_600) return `${Math.floor(seconds / 60)}m`;
  if (seconds < 86_400) return `${Math.floor(seconds / 3_600)}h`;
  return `${Math.floor(seconds / 86_400)}d`;
}
