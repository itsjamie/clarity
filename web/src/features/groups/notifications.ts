import type { GroupChannel, GroupSnapshot } from '@/generated/protocol';

export interface Attention { group: GroupSnapshot; channel: GroupChannel; count: number; kind: 'unread' | 'mention' }

// Derive attention directly from the latest projection. Repeated snapshots
// replace the same rows and never enqueue a notification or retain content.
export function attention(groups: GroupSnapshot[]): Attention[] {
  return groups.flatMap(group => {
    if (group.direct && group.direct.state !== 'active') return [];
    return group.channels.flatMap(channel => {
      if (channel.kind !== 'text') return [];
      const kind = channel.notificationMode === 'mentions' ? 'mention' : 'unread';
      const count = channel.notificationMode === 'all' ? channel.unread
        : channel.notificationMode === 'mentions' ? channel.mentions : 0;
      return count ? [{ group, channel, count, kind }] : [];
    });
  });
}

/** How a conversation is marked when it has something new, the same in every
 * list and on the desktop. Red counts what is for you: a mention, and in a
 * direct message whatever its setting makes news. White counts anything else
 * that is unread. A muted conversation has no mark, only a quiet number beside
 * its bell. */
export function markOf({ unread = 0, mentions = 0, notificationMode }: GroupChannel, direct = false) {
  if (notificationMode === 'muted') return { count: 0, kind: 'unread' as const };
  if (direct && notificationMode === 'all') return { count: unread, kind: 'direct' as const };
  return mentions > 0 ? { count: mentions, kind: 'mention' as const } : { count: unread, kind: 'unread' as const };
}

/** What the tile of a group tells: whether anything waits, and how many
 * mentions. */
export function groupActivity(group: GroupSnapshot) {
  const mentions = group.channels.filter(channel => channel.kind === 'text' && channel.notificationMode !== 'muted')
    .reduce((sum, channel) => sum + (channel.mentions ?? 0), 0);
  return { unread: attention([group]).length > 0, mentions };
}

/** The same for all groups together, which is one tab on a phone. */
export function groupsActivity(groups: GroupSnapshot[]) {
  const each = groups.filter(group => !group.direct).map(groupActivity);
  return { unread: each.some(group => group.unread), mentions: each.reduce((sum, group) => sum + group.mentions, 0) };
}

/** What waits under Home: messages and requests from people. */
export function homeCount(groups: GroupSnapshot[], friendRequests: number) {
  const directs = groups.filter(group => group.direct && !hidden(group));
  return attention(directs).reduce((sum, item) => sum + item.count, 0) +
    directs.filter(group => group.direct!.state === 'incoming').length + friendRequests;
}

/** A blocked person is out of every list. */
function hidden(group: GroupSnapshot) {
  return group.members.some(member => member.blocked);
}

const priority = { incoming: 0, active: 1, outgoing: 2, archived: 3 };

/** Direct messages for a list: requests to answer, conversations, then what you
 * wait for and what has ended. Each part keeps the order of the server, which
 * has the conversation with the newest message first. */
export function directRows(groups: GroupSnapshot[]) {
  return groups.filter(group => group.direct && !hidden(group)).sort((a, b) => priority[a.direct!.state] - priority[b.direct!.state]);
}

export function recipients(group: GroupSnapshot, channel: GroupChannel, code: string) {
  if (!channel.notificationMode || channel.kind !== 'text') return [];
  if (group.direct) return group.direct.state === 'active' && group.direct.peer !== code ? [group.direct.peer] : [];
  return group.members.filter(member => !member.blocked && member.code !== code).map(member => member.code);
}
