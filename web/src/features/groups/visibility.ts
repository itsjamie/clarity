import type { GroupCommand, GroupMember, GroupSnapshot } from '@/generated/protocol';

/** The one question about being seen, asked where people join. The settings of
 * a group split it in two. The desktop asks the same. */
export const showMeLabel = 'Show when I’m online or in a call';
export const showMeHint = 'Members of the group see it. You can change it in the group’s menu.';

/** Members see that this device is online, and which call it is in. */
export function showsMe({ showPresence, showVoice, voiceEnabled }: GroupSnapshot) {
  return showPresence && (!voiceEnabled || showVoice === true);
}

/** Lets the members of a group see this device, or hides it from them. */
export function showMe(groupId: string, visible: boolean): Extract<GroupCommand, { type: 'setPresence' }> {
  return { type: 'setPresence', groupId, visible, includeVoice: visible };
}

/** Nobody else can tell that you are here. Another device of yours may still
 * show you. */
export function looksOffline(group: GroupSnapshot, you: GroupMember) {
  return !group.showPresence && !you.online;
}
