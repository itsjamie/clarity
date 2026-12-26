import type { DirectConversation, GroupSnapshot } from '@/generated/protocol';
import type { Contact } from '@/lib/identity/contacts-store';
import { resolveNames } from './names';

const mara = 'clr-MARA-MARA';
const dan = 'clr-DANI-DANI';
const me = 'clr-MEME-MEME';

const contact = (code: string, name: string, sharedName?: string): Contact => ({ code, name, sharedName, addedAt: 1, confirmed: true });
const group = (names: Record<string, string | undefined>, more: Partial<GroupSnapshot> = {}): GroupSnapshot => ({
  id: 'g', name: 'Friends', channels: [], bans: [], invites: [], showPresence: false,
  members: Object.entries(names).map(([code, name]) => ({ code, name, role: 'member', blocked: false, online: false })),
  ...more,
});
const direct = (name: string | undefined, state: DirectConversation['state']) =>
  group({}, { id: 'dm', direct: { peer: mara, name, state } });

describe('names', () => {
  it('shows a contact added without a nickname by their shared name or code, never blank', () => {
    const groups = [group({ [mara]: 'Captain', [dan]: '' })];
    for (const blank of ['', '   ', '\u00a0\t']) {
      const names = resolveNames([contact(mara, blank), contact(dan, blank)], groups);
      expect(names.nameOf(mara)).toBe('Captain');
      expect(names.nameOf(dan)).toBe(dan);
      expect(names.contactName(dan)).toBeUndefined();
      expect(names.author(groups[0]!, dan)).toEqual({ name: dan, former: false });
      expect(names.author(group({}), dan)).toEqual({ name: 'Former member', former: true });
    }
  });

  it('prefers your name for someone, then theirs, then the code', () => {
    const groups = [group({ [mara]: 'Captain', [dan]: ' ' })];
    expect(resolveNames([contact(mara, 'Mara K')], groups).nameOf(mara)).toBe('Mara K');
    expect(resolveNames([contact(mara, 'Mara K')], groups).sharedName(mara)).toBe('Captain');
    expect(resolveNames([contact(mara, 'mara mara')], groups).nameOf(mara)).toBe('Captain');
    const names = resolveNames([], groups);
    expect(names.nameOf(mara)).toBe('Captain');
    expect(names.sharedName(dan)).toBeUndefined();
    expect(names.nameOf(dan)).toBe(dan);
    // An older server sends no names at all.
    expect(resolveNames([], [group({ [mara]: undefined })]).nameOf(mara)).toBe(mara);
  });

  it('calls a friend without a nickname what they told their friends', () => {
    const contacts = [contact(mara, '', 'Captain'), contact(dan, 'Dan', 'Daniel')];
    const names = resolveNames(contacts, []);
    expect(names.nameOf(mara)).toBe('Captain');
    expect(names.sharedName(mara)).toBe('Captain');
    expect(names.contactName(mara)).toBeUndefined();
    expect(names.nameOf(dan)).toBe('Dan');
    expect(names.sharedName(dan)).toBe('Daniel');
    // Also after they left a group.
    expect(names.author(group({}), mara)).toEqual({ name: 'Captain', former: true });
    // A group shows the name of now, and an ended conversation an older one.
    expect(resolveNames(contacts, [group({ [mara]: 'Commodore' })]).nameOf(mara)).toBe('Commodore');
    expect(resolveNames(contacts, [direct('Cadet', 'archived')]).nameOf(mara)).toBe('Captain');
  });

  it('names the peer of a direct message before and after it ends', () => {
    for (const state of ['incoming', 'outgoing', 'active', 'archived'] as const) {
      expect(resolveNames([], [direct('Captain', state)]).nameOf(mara)).toBe('Captain');
      expect(resolveNames([], [direct(undefined, state)]).nameOf(mara)).toBe(mara);
    }
  });

  it('prefers a name in use now to one kept from before', () => {
    const banned = group({}, { bans: [mara], banNames: [{ code: mara, name: 'Older name' }] });
    const groups = [direct('Old name', 'archived'), banned, group({ [mara]: 'Captain' })];
    const listed = [{ code: mara, name: 'Oldest name' }];
    const name = (from: GroupSnapshot[]) => resolveNames([], from, undefined, listed).nameOf(mara);
    expect(name(groups)).toBe('Captain');
    expect(name(groups.slice(0, 2))).toBe('Old name');
    expect(name([banned])).toBe('Older name');
    expect(name([])).toBe('Oldest name');
    expect(name([direct('Old name', 'archived'), { ...direct('Captain', 'active'), id: 'dm2' }])).toBe('Captain');
  });

  it('calls you what others see, then your display name', () => {
    const you = { code: me, name: ' Jamie S ' };
    expect(resolveNames([], [group({ [me]: 'Jamie' })], you).nameOf(me)).toBe('Jamie');
    expect(resolveNames([], [group({ [me]: '' })], you).nameOf(me)).toBe('Jamie S');
    expect(resolveNames([], [], { code: me, name: ' ' }).nameOf(me)).toBe(me);
  });

  it('calls an author who left the group a former member unless they are a contact', () => {
    const here = group({ [me]: 'Jamie' });
    // Their name in another group says nothing about this one.
    const names = resolveNames([contact(mara, 'Mara K')], [here, group({ [dan]: 'Dan' })], { code: me, name: 'Jamie' });
    expect(names.author(here, mara)).toEqual({ name: 'Mara K', former: true });
    expect(names.author(here, dan)).toEqual({ name: 'Former member', former: true });
    expect(names.author(here, me)).toEqual({ name: 'Jamie', former: false });
  });

  it('never calls anyone in a direct message a former member', () => {
    for (const state of ['active', 'archived'] as const) {
      // A direct message has no member list.
      const dm = direct('Captain', state);
      const names = resolveNames([], [dm], { code: me, name: 'Jamie' });
      expect(names.author(dm, mara)).toEqual({ name: 'Captain', former: false });
      expect(names.author(dm, me)).toEqual({ name: 'Jamie', former: false });
    }
  });
});
