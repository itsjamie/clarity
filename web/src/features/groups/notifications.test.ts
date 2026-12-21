import type { GroupSnapshot, GroupChannel } from '@/generated/protocol';
import { anchor, attention, countLabel, mentionToken, recipients } from './notifications';
import { transition, type GroupsState } from './groups-machine';

const channel: GroupChannel = { id: 'chat', name: 'chat', kind: 'text', notificationMode: 'all', unread: 3, mentions: 1 };
const group: GroupSnapshot = {
  id: 'private-id', name: 'Games', members: ['me', 'peer', 'blocked'].map(code => ({
    code, role: 'member', blocked: code === 'blocked', online: false,
  })), channels: [channel], invites: [], bans: [], showPresence: false,
};
const dm: GroupSnapshot = { ...group, members: [], direct: { peer: 'friend', state: 'active' } };

describe('conversation notifications', () => {
  it('projects at most one item per eligible conversation without exposing IDs in link targets', () => {
    const mixed: GroupSnapshot = { ...group, channels: [
      channel, { ...channel, notificationMode: 'mentions', mentions: 0 },
      { ...channel, notificationMode: 'muted' }, { ...channel, kind: 'voice' },
      { ...channel, notificationMode: undefined }, { ...channel, unread: 0 },
    ] };
    const groups = [mixed, { ...dm, channels: [{ ...channel, notificationMode: 'mentions' as const }] }];
    const expected = [
      { anchor: anchor(0, 0), label: 'Games / chat', badge: '3 unread' },
      { anchor: anchor(1, 0), label: 'DM with friend', badge: '1 mention' },
    ];
    expect(attention(groups)).toEqual(expected);
    expect(attention(groups)).toEqual(expected);
    expect(attention([{ ...dm, direct: { peer: 'friend', state: 'incoming' } }])).toEqual([]);
    expect(countLabel(100, 'mention')).toBe('99+ mentions');
  });

  it('only offers unblocked peers on supported channels and inserts full tokens at the selection', () => {
    expect(recipients(group, channel, 'me')).toEqual(['peer']);
    expect(recipients(dm, channel, 'me')).toEqual(['friend']);
    expect(recipients(group, { ...channel, notificationMode: undefined }, 'me')).toEqual([]);
    expect(mentionToken('hi there', 2, 2, 'peer')).toBe(' @peer');
    expect(mentionToken('hi there', 3, 8, 'peer')).toBe('@peer ');
    expect(mentionToken('hi!', 2, 2, 'peer')).toBe(' @peer ');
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
