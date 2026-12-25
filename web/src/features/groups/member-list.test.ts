import type { GroupChannel, GroupMember } from '@/generated/protocol';
import { byCall, byName, byPresence, withCall } from './member-list';

const member = (code: string, change: Partial<GroupMember> = {}): GroupMember => ({ code, role: 'member', online: false, blocked: false, ...change });
const codes = (members: readonly GroupMember[]) => members.map(item => item.code);

it('sorts members by the names that people see', () => {
  const names: Record<string, string> = { a: 'zoe', b: 'Émile', c: 'Dan 10', d: 'Dan 9' };
  expect(codes(byName([member('a'), member('b'), member('c'), member('d')], code => names[code]!))).toEqual(['d', 'c', 'b', 'a']);
});

it('never lists a blocked person as online', () => {
  const { online, offline } = byPresence([member('mara', { online: true }), member('dan', { online: true, blocked: true }), member('kim')]);
  expect(codes(online)).toEqual(['mara']);
  expect(codes(offline)).toEqual(['dan', 'kim']);
});

it('leaves someone in their part of the list while they are held there', () => {
  const now = [member('mara'), member('dan', { online: true })];
  expect(codes(byPresence(now, { code: 'mara', online: true }).online)).toEqual(['mara', 'dan']);
  expect(codes(byPresence(now, { code: 'dan', online: false }).offline)).toEqual(['mara', 'dan']);
});

it('puts the people of each call together, in the order of the channels', () => {
  const channels: GroupChannel[] = [{ id: 'games', name: 'Games', kind: 'voice' }, { id: 'lounge', name: 'Lounge', kind: 'voice' }];
  const online = [member('mara', { voiceChannelId: 'lounge' }), member('dan'), member('kim', { voiceChannelId: 'games' }), member('lin', { voiceChannelId: 'gone' })];
  const parts = byCall(online, channels);
  expect(parts.calls.map(({ channel, members }) => [channel.name, codes(members)])).toEqual([['Games', ['kim']], ['Lounge', ['mara']]]);
  expect(codes(parts.others)).toEqual(['dan', 'lin']);
  // They stay while the keyboard is on them, wherever they go.
  const held = byCall(online, channels, { code: 'mara', online: true });
  expect(codes(held.others)).toEqual(['mara', 'dan', 'lin']);
  expect(byCall([member('mara')], channels, { code: 'mara', online: true, channelId: 'lounge' }).calls).toHaveLength(1);
});

it('counts the people of your call as here, also when they hide from the group', () => {
  const members = withCall([member('mara'), member('dan', { blocked: true }), member('kim')], 'lounge', ['mara', 'dan']);
  expect(members[0]).toMatchObject({ online: true, voiceChannelId: 'lounge' });
  expect(codes(byPresence(members).online)).toEqual(['mara']);
  expect(members[2]).toEqual(member('kim'));
});
