import type { IconName } from '@/components/ui/icon';
import type { GroupMember, GroupSnapshot } from '@/generated/protocol';
import { canRemove, isOwner } from './session/permissions';

export type MemberActionId = 'promote' | 'demote' | 'transfer' | 'kick' | 'ban' | 'block' | 'unblock';
export interface MemberAction { id: MemberActionId; label: string; icon: IconName; danger?: true }

/** What this account may do with someone in a group, in the order to show.
 * The server decides again. */
export function memberActions(group: GroupSnapshot, you: string, member: GroupMember): MemberAction[] {
  if (member.code === you) return [];
  const actions: MemberAction[] = [];
  if (isOwner(group, you)) {
    actions.push(member.role === 'moderator' ? { id: 'demote', label: 'Remove as moderator', icon: 'shield' }
      : { id: 'promote', label: 'Make moderator', icon: 'shield' });
    actions.push({ id: 'transfer', label: 'Give ownership', icon: 'crown' });
  }
  if (canRemove(group, you, member)) {
    actions.push({ id: 'kick', label: 'Remove from group', icon: 'person-remove', danger: true }, { id: 'ban', label: 'Ban from group', icon: 'ban', danger: true });
  }
  actions.push(member.blocked ? { id: 'unblock', label: 'Unblock', icon: 'eye' } : { id: 'block', label: 'Block', icon: 'eye-off', danger: true });
  return actions;
}
