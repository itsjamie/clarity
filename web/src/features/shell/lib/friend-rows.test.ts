import type { FriendPresence } from '@/generated/protocol';
import { group, member } from '@/testing/groups-server';
import { formatLastSeen, friendRows, hereWords, liveRooms, openWords, presenceWords } from './friend-rows';

const contact = (code: string, name = '', change: { confirmed?: boolean; pinned?: boolean } = {}) =>
  ({ code, name, confirmed: true, addedAt: 0, ...change });
const seen = (code: string, change: Partial<FriendPresence> = {}): FriendPresence =>
  ({ code, online: false, lastSeenSecondsAgo: null, hosting: null, ...change });
const hosting = (sharingState: 'live' | 'paused' | 'idle', viewerCount = 0) =>
  ({ roomId: 'r', viewerUrl: 'https://example.test/r/r', viewerCount, sharingState });

// W2: a friend who was accepted without a nickname had an empty name.
it('calls a friend without a nickname by what everyone else calls them', () => {
  const names: Record<string, string> = { 'clr-MARA-AAAA': 'Mara' };
  const rows = friendRows([contact('clr-MARA-AAAA'), contact('clr-DANN-AAAA')], [], code => names[code] ?? code);
  expect(rows.map(row => row.name)).toEqual(['clr-DANN-AAAA', 'Mara']);
});

it('puts who is online first, then who was here last', () => {
  const rows = friendRows(['a', 'b', 'c', 'd'].map(code => contact(code)),
    [seen('b', { lastSeenSecondsAgo: 500 }), seen('c', { lastSeenSecondsAgo: 60 }), seen('d', { online: true })], code => code);
  expect(rows.map(row => row.code)).toEqual(['d', 'c', 'b', 'a']);
  expect(rows.map(presenceWords)).toEqual(['Online', 'Last seen 1m ago', 'Last seen 8m ago', 'Offline']);
  expect(presenceWords({ presence: 'offline', lastSeenSecondsAgo: 20 })).toBe('Last seen just now');
});

it('shows a friend as online while a group you share sees them, and says nothing while nobody can tell', () => {
  const contacts = [contact('mara'), contact('dan'), contact('kim')];
  const crew = group({ members: [member('mara', { online: true }), member('dan')] });
  const presence = (...from: Parameters<typeof friendRows>) => Object.fromEntries(friendRows(...from).map(row => [row.code, row.presence]));
  expect(presence(contacts, [seen('mara', { lastSeenSecondsAgo: 5 }), seen('dan')], code => code, [crew]))
    .toEqual({ mara: 'online', dan: 'offline', kim: 'none' });
  expect(presence(contacts, undefined, code => code, [crew])).toEqual({ mara: 'online', dan: 'none', kim: 'none' });
});

it('leads each part of the list with the pinned friends, and ends it with those who have not answered', () => {
  const rows = friendRows([
    contact('asked', '', { confirmed: false, pinned: true }), contact('away'), contact('away pinned', '', { pinned: true }),
    contact('here'), contact('here pinned', '', { pinned: true }), contact('room'),
  ], [
    seen('away', { lastSeenSecondsAgo: 5 }), seen('away pinned', { lastSeenSecondsAgo: 900 }),
    seen('here', { online: true }), seen('here pinned', { online: true }), seen('room', { online: true, hosting: hosting('idle') }),
  ], code => code);
  expect(rows.map(row => row.code)).toEqual(['room', 'here pinned', 'here', 'away pinned', 'away', 'asked']);
});

it('puts rooms that share a screen before the rest', () => {
  const rows = friendRows(['a', 'b', 'c', 'd'].map(code => contact(code)),
    [seen('a', { hosting: hosting('idle') }), seen('b', { hosting: hosting('live', 4) }), seen('c', { hosting: hosting('paused') })], code => code);
  expect(liveRooms(rows).map(row => row.code)).toEqual(['b', 'c', 'a']);
  // Whoever hosts is there too.
  expect(liveRooms(rows).map(row => hereWords(row.hosting))).toEqual(['5 here', '1 here', '1 here']);
});

it('says whose room is open, or how many there are', () => {
  const rooms = [{ name: 'Mara' }, { name: 'Dan' }];
  expect([0, 1, 2].map(count => openWords(rooms.slice(0, count)))).toEqual([undefined, 'Mara has a room open', '2 friends have a room open']);
  expect([0, 1].map(count => openWords(rooms.slice(0, count), true))).toEqual(['your room is still open', 'your room is still open, Mara has a room open']);
});

it('says when someone left, also a moment ago', () => {
  expect([0, 59, 60, 3_599, 3_600, 86_399, 86_400, 1_000_000].map(formatLastSeen))
    .toEqual(['just now', 'just now', '1m', '59m', '1h', '23h', '1d', '11d']);
});
