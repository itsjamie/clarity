import type { GroupSnapshot } from '@/generated/protocol';

/** The conversation or the open request with someone. One that ended does not
 * count, because it never stands in the way of a new one. */
export function directWith(groups: GroupSnapshot[], code: string) {
  return groups.find(group => group.direct?.peer === code && group.direct.state !== 'archived');
}

/** A group in which someone can be asked for a direct message. */
export function sharedGroup(groups: GroupSnapshot[], code: string) {
  return groups.find(group => !group.direct && group.members.some(member => member.code === code && !member.blocked));
}
