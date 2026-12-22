import type { GroupChannel, GroupSnapshot } from '@/generated/protocol';

// Derive attention directly from the latest projection. Repeated snapshots
// replace the same rows and never enqueue a notification or retain content.
export function attention(groups: GroupSnapshot[]) {
  return groups.flatMap((group, index) => {
    if (group.direct && group.direct.state !== 'active') return [];
    return group.channels.flatMap((channel, offset) => {
      if (channel.kind !== 'text') return [];
      const count = channel.notificationMode === 'all' ? channel.unread
        : channel.notificationMode === 'mentions' ? channel.mentions : 0;
      if (!count) return [];
      return [{
        anchor: anchor(index, offset),
        label: group.direct ? 'DM with ' + group.direct.peer : group.name + ' / ' + channel.name,
        badge: countLabel(count, channel.notificationMode === 'mentions' ? 'mention' : 'unread'),
      }];
    });
  });
}

// Keep private account, group and channel identifiers out of URL fragments.
export function anchor(index: number, offset: number) {
  return 'conversation-' + index + '-' + offset;
}

export function countLabel(count: number, kind: 'unread' | 'mention') {
  return (count >= 100 ? '99+' : count) + ' ' + kind + (kind === 'mention' && count !== 1 ? 's' : '');
}

export function recipients(group: GroupSnapshot, channel: GroupChannel, code: string) {
  if (!channel.notificationMode || channel.kind !== 'text') return [];
  if (group.direct) return group.direct.state === 'active' && group.direct.peer !== code ? [group.direct.peer] : [];
  return group.members.filter(member => !member.blocked && member.code !== code).map(member => member.code);
}

export function mentionToken(body: string, start: number, end: number, code: string) {
  const leading = start > 0 && !/\s/u.test(body[start - 1]!) ? ' ' : '';
  const trailing = end === body.length || !/\s/u.test(body[end]!) ? ' ' : '';
  return leading + '@' + code + trailing;
}
