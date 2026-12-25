import type { GroupMember, GroupSnapshot } from '@/generated/protocol';
import { callOf, callSentence, callsNow, inPlace } from './calls';

const member = (code: string, change: Partial<GroupMember> = {}): GroupMember =>
  ({ code, role: 'member', online: true, blocked: false, voiceChannelId: 'lounge', ...change });
const crew = (members: GroupMember[], change: Partial<GroupSnapshot> = {}): GroupSnapshot => ({
  id: 'g', name: 'Weekend crew', voiceEnabled: true, showPresence: true, bans: [], invites: [], members,
  channels: [{ id: 'lounge', name: 'Lounge', kind: 'voice' }, { id: 'empty', name: 'Empty', kind: 'voice' }], ...change,
});

const none = { kind: 'none' } as const;

it('finds the calls that others are in, and leaves you out of the people', () => {
  const [call, ...rest] = callsNow([crew([member('me'), member('mara'), member('dan')])], 'me', none);
  expect(rest).toEqual([]);
  expect(call).toMatchObject({ channel: { id: 'lounge' }, people: ['mara', 'dan'] });
  // Another device of yours.
  expect(callsNow([crew([member('me')])], 'me', none)).toEqual([]);
});

it('leaves your own call to the call panel from the moment you join, whoever is in it', () => {
  const groups = [crew([member('me'), member('mara'), member('dan', { voiceChannelId: 'empty' })])];
  for (const kind of ['joining', 'connected', 'reconnecting'] as const) {
    expect(callsNow(groups, 'me', { kind, groupId: 'g', channelId: 'lounge' })).toMatchObject([{ channel: { id: 'empty' }, people: ['dan'] }]);
  }
});

it('knows which call a friend is in, also when it is yours', () => {
  const groups = [crew([member('mara', { voiceChannelId: undefined })], { id: 'other' }), crew([member('me'), member('mara')])];
  expect(callOf(groups, 'mara')).toMatchObject({ group: { id: 'g' }, channel: { name: 'Lounge' } });
  expect(callOf(groups, 'dan')).toBeUndefined();
  expect(callOf([crew([member('mara', { blocked: true })])], 'mara')).toBeUndefined();
});

it('leaves out blocked people, those who are gone and servers without calls', () => {
  expect(callsNow([crew([member('mara', { blocked: true }), member('dan', { online: false })])], 'me', none)).toEqual([]);
  expect(callsNow([crew([member('mara')], { voiceEnabled: false })], 'me', none)).toEqual([]);
});

it('keeps everyone in their place, you first, whichever way the call meets them', () => {
  const group = crew([member('mara'), member('me'), member('dan'), member('kim')]);
  const order = (...codes: string[]) => inPlace(codes, code => code, group, 'me');
  expect(order('mara', 'me', 'kim')).toEqual(['me', 'mara', 'kim']);
  expect(order('me', 'kim', 'dan', 'mara')).toEqual(['me', 'mara', 'dan', 'kim']);
  // Somebody can still talk for a moment after they left the group.
  expect(order('gone', 'kim', 'mara')).toEqual(['mara', 'kim', 'gone']);
});

it('names a few people and counts the rest', () => {
  expect(callSentence(['Mara'], 'Lounge')).toBe('Mara is in Lounge');
  expect(callSentence(['Mara', 'Dan'], 'Lounge')).toBe('Mara and Dan are in Lounge');
  expect(callSentence(['Mara', 'Dan', 'Kim'], 'Lounge')).toBe('Mara, Dan and Kim are in Lounge');
  expect(callSentence(['Mara', 'Dan', 'Kim', 'Lee', 'Ada'], 'Lounge')).toBe('Mara, Dan and 3 others are in Lounge');
});
