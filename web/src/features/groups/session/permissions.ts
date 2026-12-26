import type { GroupMember, GroupRole, GroupSnapshot } from '@/generated/protocol';

/** What this account may do in a group. The server decides again on every
 * command. These only choose which controls to offer. */
function roleOf(group: GroupSnapshot, code: string): GroupRole | undefined {
  return group.members.find(member => member.code === code)?.role;
}

export function isOwner(group: GroupSnapshot, code: string) {
  return roleOf(group, code) === 'owner';
}

/** Channels, invitations and bans. */
export function canManage(group: GroupSnapshot, code: string) {
  const role = roleOf(group, code);
  return role === 'owner' || role === 'moderator';
}

/** Removing or banning. Moderators act on plain members only. */
export function canRemove(group: GroupSnapshot, code: string, member: GroupMember) {
  if (member.code === code || member.role === 'owner') return false;
  return isOwner(group, code) || (canManage(group, code) && member.role === 'member');
}

export const roleNames: Record<GroupRole, string> = { owner: 'Owner', moderator: 'Moderator', member: 'Member' };
