import type { GroupChannel, GroupMember } from '@/generated/protocol';

/** Someone who stays in their part of the list for now: online or offline, in
 * the call of a channel, or with everyone in one list while nobody tells who is
 * here. Without a code it is nobody. */
export interface Held { code?: string; online?: boolean; channelId?: string }

/** Members by the names that people see. */
export function byName(members: readonly GroupMember[], nameOf: (code: string) => string) {
  const names = new Map(members.map(({ code }) => [code, nameOf(code)]));
  return [...members].sort((one, other) => names.get(one.code)!.localeCompare(names.get(other.code)!, undefined, { sensitivity: 'base', numeric: true }));
}

/** Members in two parts. A blocked person never counts as online. */
export function byPresence(members: readonly GroupMember[], held?: Held) {
  const here = (member: GroupMember) => member.code === held?.code ? held.online : member.online && !member.blocked;
  return { online: members.filter(here), offline: members.filter(member => !here(member)) };
}

/** Everyone who is online in the parts that say what they do: the people of
 * each call, in the order of the channels, and the ones in no call. */
export function byCall(online: readonly GroupMember[], channels: readonly GroupChannel[], held?: Held) {
  const calls = channels.map(channel => ({
    channel, members: online.filter(({ code, voiceChannelId }) => (code === held?.code ? held.channelId : voiceChannelId) === channel.id),
  })).filter(({ members }) => members.length > 0);
  return { calls, others: online.filter(member => !calls.some(({ members }) => members.includes(member))) };
}

/** The members with the people of your call as here. The server only shows who
 * agreed to be seen, but nobody can hide from a call they are in. */
export function withCall(members: readonly GroupMember[], channelId: string, people: readonly string[]): readonly GroupMember[] {
  return members.map(member => people.includes(member.code) ? { ...member, online: true, voiceChannelId: channelId } : member);
}
