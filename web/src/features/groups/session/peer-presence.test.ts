import type { FriendPresence, GroupSnapshot } from '@/generated/protocol';
import { peerPresence } from './peer-presence';

const peer = 'clr-MARA-AAAA';
const contact = { code: peer, name: '', confirmed: true, addedAt: 0 };
const friend = (online: boolean): FriendPresence => ({ code: peer, online, lastSeenSecondsAgo: null, hosting: null });
const group = (online: boolean, direct?: GroupSnapshot['direct']) => ({
  id: 'g', name: 'Crew', showPresence: false, channels: [], invites: [], bans: [], direct,
  members: [{ code: peer, role: 'member', online, blocked: false }],
}) as unknown as GroupSnapshot;

it('does not call someone offline when nobody knows', () => {
  const direct = group(false, { peer, state: 'active' });
  expect(peerPresence(peer, [direct], [], [])).toBe('none');
  // Members who hide look offline to the group. That says nothing about them.
  expect(peerPresence(peer, [direct, group(false)], [], [])).toBe('none');
  expect(peerPresence(peer, [direct], [contact], undefined)).toBe('none');
  expect(peerPresence(peer, [direct], [{ ...contact, confirmed: false }], [friend(false)])).toBe('none');
});

it('knows it from a friend or from a shared group', () => {
  expect(peerPresence(peer, [], [contact], [friend(true)])).toBe('online');
  expect(peerPresence(peer, [], [contact], [friend(false)])).toBe('offline');
  expect(peerPresence(peer, [group(true)], [], [])).toBe('online');
  expect(peerPresence(peer, [group(true)], [contact], [friend(false)])).toBe('online');
});
