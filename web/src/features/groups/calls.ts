import type { GroupChannel, GroupSnapshot } from '@/generated/protocol';
import { listFormat } from './names';
import { inCall, type Call } from './session/call-state';

/** The people are the others in the call. */
export interface GroupCall { group: GroupSnapshot; channel: GroupChannel; people: string[] }

/** The calls that other people are in, as far as they agreed to be seen. Your
 * own is not among them, because the call panel has it on every page. */
export function callsNow(groups: GroupSnapshot[], you: string, call: Call): GroupCall[] {
  return groups.filter(group => group.voiceEnabled).flatMap(group => group.channels.flatMap(channel => {
    if (channel.kind !== 'voice' || inCall(call, { groupId: group.id, channelId: channel.id })) return [];
    const people = group.members.filter(member => member.voiceChannelId === channel.id &&
      member.online && !member.blocked && member.code !== you).map(member => member.code);
    return people.length > 0 ? [{ group, channel, people }] : [];
  }));
}

/** The call someone is in, as far as a group you share shows it. */
export function callOf(groups: GroupSnapshot[], code: string) {
  return callsNow(groups, '', { kind: 'none' }).find(({ people }) => people.includes(code));
}

/** The people of one call, you first and then as the group lists them. The call
 * meets them in an order of its own, and nobody should change places because
 * you joined. */
export function inPlace<T>(people: readonly T[], codeOf: (person: T) => string, group: Pick<GroupSnapshot, 'members'>, you: string) {
  const places = new Map(group.members.map(({ code }, index) => [code, index]));
  const place = (code: string) => code === you ? -1 : places.get(code) ?? places.size;
  return [...people].sort((one, other) => place(codeOf(one)) - place(codeOf(other)));
}

/** "Mara and Dan are in Lounge", with at most three names. */
export function callSentence(names: string[], channel: string) {
  const shown = names.length > 3 ? [...names.slice(0, 2), names.length - 2 + ' others'] : names;
  return listFormat.format(shown) + (names.length === 1 ? ' is in ' : ' are in ') + channel;
}
