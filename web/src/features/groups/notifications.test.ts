import type { GroupSnapshot, GroupChannel } from '@/generated/protocol';
import { attention, directRows, groupActivity, groupsActivity, homeCount, markOf, recipients } from './notifications';
import { transition, type GroupsState } from './session/groups-machine';

const channel: GroupChannel = { id: 'chat', name: 'chat', kind: 'text', notificationMode: 'all', unread: 3, mentions: 1 };
const group: GroupSnapshot = {
  id: 'private-id', name: 'Games', members: ['me', 'peer', 'blocked'].map(code => ({
    code, role: 'member', blocked: code === 'blocked', online: false,
  })), channels: [channel], invites: [], bans: [], showPresence: false,
};
const dm: GroupSnapshot = { ...group, members: [], direct: { peer: 'friend', state: 'active' } };

describe('conversation notifications', () => {
  it('projects at most one item per eligible conversation', () => {
    const mixed: GroupSnapshot = { ...group, channels: [
      channel, { ...channel, notificationMode: 'mentions', mentions: 0 },
      { ...channel, notificationMode: 'muted' }, { ...channel, kind: 'voice' },
      { ...channel, notificationMode: undefined }, { ...channel, unread: 0 },
    ] };
    const groups = [mixed, { ...dm, channels: [{ ...channel, notificationMode: 'mentions' as const }] }];
    const expected = [
      { group: mixed, channel, count: 3, kind: 'unread' },
      { group: groups[1], channel: { ...channel, notificationMode: 'mentions' }, count: 1, kind: 'mention' },
    ];
    expect(attention(groups)).toEqual(expected);
    expect(attention(groups)).toEqual(expected);
    expect(attention([{ ...dm, direct: { peer: 'friend', state: 'incoming' } }])).toEqual([]);
  });

  it('leaves muted channels out of the tile of their group', () => {
    const muted = { ...channel, notificationMode: 'muted' as const };
    expect(groupActivity({ ...group, channels: [muted] })).toEqual({ unread: false, mentions: 0 });
    expect(groupActivity({ ...group, channels: [muted, channel] })).toEqual({ unread: true, mentions: 1 });
    // Only mentions were asked for, and there is none.
    expect(groupActivity({ ...group, channels: [{ ...channel, notificationMode: 'mentions', mentions: 0 }] }))
      .toEqual({ unread: false, mentions: 0 });
  });

  it('adds up the groups, without the direct messages, for the one tab of a phone', () => {
    const quiet: GroupSnapshot = { ...group, channels: [{ ...channel, unread: 0, mentions: 0 }] };
    const news: GroupSnapshot = { ...group, channels: [{ ...channel, mentions: 0 }] };
    expect(groupsActivity([quiet, dm])).toEqual({ unread: false, mentions: 0 });
    expect(groupsActivity([quiet, news])).toEqual({ unread: true, mentions: 0 });
    expect(groupsActivity([group, news, group])).toEqual({ unread: true, mentions: 2 });
  });

  it('marks what is for you apart from what is only new', () => {
    expect(markOf({ ...channel, mentions: 0 })).toEqual({ count: 3, kind: 'unread' });
    expect(markOf(channel)).toEqual({ count: 1, kind: 'mention' });
    expect(markOf({ ...channel, mentions: 0 }, true)).toEqual({ count: 3, kind: 'direct' });
    // Only mentions were asked for, also in a direct message.
    expect(markOf({ ...channel, notificationMode: 'mentions', mentions: 0 }, true)).toEqual({ count: 3, kind: 'unread' });
    expect(markOf({ ...channel, notificationMode: 'mentions' }, true)).toEqual({ count: 1, kind: 'mention' });
  });

  it('gives a muted conversation no mark, whatever is in it', () => {
    for (const direct of [false, true]) expect(markOf({ ...channel, notificationMode: 'muted' }, direct).count).toBe(0);
  });

  it('counts unread DMs and requests under Home, but nobody who is blocked', () => {
    const active = { ...dm, id: 'a' };
    const request: GroupSnapshot = { ...dm, id: 'r', channels: [], direct: { peer: 'new', state: 'incoming' } };
    const blocked = { ...dm, id: 'b', members: group.members };
    expect(homeCount([group, active, request, blocked], 2)).toBe(3 + 1 + 2);
    expect(homeCount([group], 0)).toBe(0);
  });

  it('lists requests first, then conversations as the server sorts them, then the rest', () => {
    const direct = (id: string, state: 'incoming' | 'active' | 'outgoing' | 'archived'): GroupSnapshot =>
      ({ ...dm, id, direct: { peer: id, state } });
    const groups = [direct('ended', 'archived'), direct('asked', 'outgoing'), direct('newest', 'active'), group,
      direct('older', 'active'), { ...direct('gone', 'active'), members: group.members }, direct('new', 'incoming')];
    expect(directRows(groups).map(row => row.id)).toEqual(['new', 'newest', 'older', 'asked', 'ended']);
  });

  it('only offers unblocked peers on supported channels', () => {
    expect(recipients(group, channel, 'me')).toEqual(['peer']);
    expect(recipients(dm, channel, 'me')).toEqual(['friend']);
    expect(recipients(group, { ...channel, notificationMode: undefined }, 'me')).toEqual([]);
  });

  it('waits for a matching snapshot and rejects stale or unsupported requests', () => {
    const ready: GroupsState = { kind: 'ready', groups: [group], notice: { kind: 'none' } };
    const event = { kind: 'request', requestId: 8, command: {
      type: 'setNotifications', groupId: group.id, channelId: channel.id, mode: 'muted',
    } } as const;
    const legacy: GroupsState = { ...ready, groups: [{ ...group, channels: [{ ...channel, notificationMode: undefined }] }] };
    expect(transition(legacy, event)).toBe(legacy);
    const pending = transition(ready, event);
    expect(pending).toMatchObject({ kind: 'pending', groups: [group] });
    const groups: GroupSnapshot[] = [{ ...group, channels: [{ ...channel, notificationMode: 'muted' }] }];
    const result = { type: 'ok', reply: { type: 'snapshot', groups } } as const;
    expect(transition(pending, { kind: 'response', response: { requestId: 7, result } })).toBe(pending);
    const updated = transition(pending, { kind: 'response', response: { requestId: 8, result } });
    expect(updated).toEqual({ ...ready, groups });
    expect(transition(updated, event)).toBe(updated);
    expect(transition(pending, { kind: 'response', response: { requestId: 8, result: {
      type: 'ok', reply: { type: 'blocks', codes: [] },
    } } })).toMatchObject({ kind: 'failed' });
  });
});
