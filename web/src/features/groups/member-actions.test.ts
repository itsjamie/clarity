import type { GroupMember, GroupRole, GroupSnapshot } from '@/generated/protocol';
import { memberActions } from './member-actions';

const member = (code: string, role: GroupRole = 'member', blocked = false): GroupMember => ({ code, role, blocked, online: true });
const group: GroupSnapshot = {
  id: 'g', name: 'Weekend crew', showPresence: true, channels: [], bans: [], invites: [],
  members: [member('owner', 'owner'), member('mod', 'moderator'), member('mod2', 'moderator'), member('mara'), member('dan', 'member', true)],
};
const ids = (you: string, code: string) => memberActions(group, you, group.members.find(item => item.code === code)!).map(action => action.id);

it('lets the owner do everything with everyone else', () => {
  expect(ids('owner', 'mara')).toEqual(['promote', 'transfer', 'kick', 'ban', 'block']);
  expect(ids('owner', 'mod')).toEqual(['demote', 'transfer', 'kick', 'ban', 'block']);
});

it('lets moderators act on plain members only', () => {
  expect(ids('mod', 'mara')).toEqual(['kick', 'ban', 'block']);
  expect(ids('mod', 'mod2')).toEqual(['block']);
  expect(ids('mod', 'owner')).toEqual(['block']);
});

it('leaves members the choice whom to block, and to take it back', () => {
  expect(ids('mara', 'owner')).toEqual(['block']);
  expect(ids('mara', 'dan')).toEqual(['unblock']);
  expect(ids('mara', 'mara')).toEqual([]);
});
