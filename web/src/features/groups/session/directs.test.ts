import { describe, expect, it } from 'vitest';
import type { GroupMember, GroupSnapshot } from '@/generated/protocol';
import { directWith, sharedGroup } from './directs';

const member = (code: string, blocked = false): GroupMember => ({ code, role: 'member', blocked, online: false });
const group = (id: string, members: GroupMember[], direct?: GroupSnapshot['direct']): GroupSnapshot =>
  ({ id, name: id, showPresence: false, channels: [], members, bans: [], invites: [], direct });

describe('who can be messaged', () => {
  it('finds the open conversation or request and ignores an ended one', () => {
    const ended = group('ended', [], { peer: 'mara', state: 'archived' });
    const open = group('open', [], { peer: 'mara', state: 'outgoing' });
    expect(directWith([ended], 'mara')).toBeUndefined();
    expect(directWith([ended, open], 'mara')).toBe(open);
    expect(directWith([open], 'dan')).toBeUndefined();
  });

  it('asks through a group you share, never through a DM or with someone you blocked', () => {
    const direct = group('direct', [member('mara')], { peer: 'mara', state: 'archived' });
    const crew = group('crew', [member('mara'), member('dan', true)]);
    expect(sharedGroup([direct], 'mara')).toBeUndefined();
    expect(sharedGroup([direct, crew], 'mara')).toBe(crew);
    expect(sharedGroup([crew], 'dan')).toBeUndefined();
  });
});
