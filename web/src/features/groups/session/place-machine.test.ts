import type { GroupRole, GroupSnapshot } from '@/generated/protocol';
import { addsFirstGroup, arrival, entrance, nowhere, placeTransition, samePlace, sectionsFor, type Place, type Places } from './place-machine';

const me = 'clr-me';
const channel = (id: string, kind: 'text' | 'voice' = 'text') => ({ id, kind, name: id + ' name' });
const group = (id: string, channels = [channel('general'), channel('plans')], role: GroupRole = 'member'): GroupSnapshot => ({
  id, name: id + ' group', channels, bans: [], invites: [], showPresence: false,
  members: [{ code: me, role, blocked: false, online: true }],
});
const direct: GroupSnapshot = { ...group('dm'), direct: { peer: 'clr-mara', state: 'active' } };
const roster = [group('crew'), group('work', [channel('lobby', 'voice')]), direct];
const conversation = (channelId: string, groupId = 'crew'): Place => ({ kind: 'conversation', groupId, channelId });

let last = 0;
const go = (places: Places, place: Place, groups = roster) =>
  placeTransition(places, { kind: 'go', place, visit: ++last, groups, code: me });
const visit = (places: Places, number: number, groups = roster) =>
  placeTransition(places, { kind: 'visit', visit: number, groups, code: me });
const update = (places: Places, groups: GroupSnapshot[], shown = true) =>
  placeTransition(places, { kind: 'roster', groups, code: me, shown });

describe('where the user is in groups', () => {
  it('opens a group at its last open text channel, else its first', () => {
    expect(entrance(roster[0]!)).toEqual(conversation('general'));
    expect(entrance(roster[0]!, 'plans')).toEqual(conversation('plans'));
    expect(entrance(roster[0]!, 'deleted')).toEqual(conversation('general'));
    expect(entrance(roster[1]!)).toEqual({ kind: 'group', groupId: 'work' });
    expect(entrance(direct)).toEqual({ kind: 'direct', groupId: 'dm' });
    const places = go(go(nowhere, conversation('plans')), { kind: 'add' });
    expect(places.channels).toEqual({ crew: 'plans' });
  });

  it('arrives at the last conversation, the first group or the page that adds one', () => {
    expect(arrival(nowhere, roster)).toEqual(conversation('general'));
    expect(arrival(nowhere, [direct])).toEqual({ kind: 'add' });
    expect(arrival(nowhere, [])).toEqual({ kind: 'add' });
    expect(addsFirstGroup({ kind: 'add' }, [direct])).toBe(true);
    expect(addsFirstGroup({ kind: 'add' }, roster)).toBe(false);
    expect(addsFirstGroup({ kind: 'direct', groupId: 'dm' }, [direct])).toBe(false);
    const places = go(go(nowhere, conversation('plans')), { kind: 'direct', groupId: 'dm' });
    expect(arrival(places, roster)).toEqual(conversation('plans'));
    expect(arrival(places, [roster[1]!])).toEqual({ kind: 'group', groupId: 'work' });
  });

  it('keeps recent conversations, the last one first', () => {
    let places = nowhere;
    const many = [group('crew', ['a', 'b', 'c', 'd', 'e', 'f'].map(id => channel(id))), direct];
    for (const id of ['a', 'b', 'c', 'd', 'e', 'f', 'b']) places = go(places, conversation(id), many);
    places = go(go(places, { kind: 'direct', groupId: 'dm' }, many), { kind: 'call' }, many);
    expect(places.recent.map(place => place.kind === 'conversation' ? place.channelId : place.kind))
      .toEqual(['direct', 'b', 'f', 'e', 'd']);
    expect(update(places, [group('crew', [channel('b')])]).recent).toEqual([conversation('b')]);
  });

  it('returns to earlier visits and forgets the ones the browser dropped', () => {
    const first = go(nowhere, conversation('general'));
    const second = go(first, conversation('plans'));
    const third = go(second, { kind: 'direct', groupId: 'dm' });
    const back = visit(third, first.visit);
    expect(back.place).toEqual(conversation('general'));
    expect(back.recent[0]).toEqual(conversation('general'));
    expect(visit(back, third.visit).place).toEqual({ kind: 'direct', groupId: 'dm' });
    expect(visit(back, first.visit)).toBe(back);
    const branch = go(back, { kind: 'add' });
    for (const gone of [second.visit, third.visit]) expect(visit(branch, gone).place).toEqual({ kind: 'none' });
    // A visit from before a reload means nothing now.
    expect(visit(nowhere, 7)).toMatchObject({ place: { kind: 'none' }, visit: 7 });
  });

  it('falls back to another channel of the group, then to none, and says why once', () => {
    const open = go(nowhere, conversation('plans'));
    const moved = update(open, [group('crew', [channel('general')])]);
    expect(moved).toMatchObject({ place: conversation('general'), loss: { kind: 'channel', name: 'plans name', group: 'crew group' } });
    expect(update(moved, [group('crew', [channel('general')])]).loss).toEqual(moved.loss);
    expect(placeTransition(moved, { kind: 'dismiss' })).not.toHaveProperty('loss');
    expect(go(moved, { kind: 'add' })).not.toHaveProperty('loss');
    expect(placeTransition(open, { kind: 'dismiss' })).toBe(open);

    expect(update(open, [direct])).toMatchObject({ place: { kind: 'none' }, loss: { kind: 'group', name: 'crew group' } });
    const settings = go(nowhere, { kind: 'group-settings', groupId: 'crew', section: 'overview' });
    expect(update(settings, [direct])).toMatchObject({ place: { kind: 'none' }, loss: { kind: 'group', name: 'crew group' } });
    const dm = go(nowhere, { kind: 'direct', groupId: 'dm' });
    expect(update(dm, [group('crew')])).toMatchObject({ place: { kind: 'none' }, loss: { kind: 'person', code: 'clr-mara' } });
    // Nobody needs to hear about a change they made or cannot see.
    expect(update(open, [direct], false)).not.toHaveProperty('loss');
    expect(update(open, roster)).toEqual(open);
  });

  it('does not report a loss when a move takes nothing away', () => {
    const empty = go(nowhere, { kind: 'group', groupId: 'work' });
    const first = update(empty, [group('work', [channel('news')])]);
    expect(first.place).toEqual(conversation('news', 'work'));
    expect(first).not.toHaveProperty('loss');
    const moderator = [group('crew', [channel('general')], 'moderator')];
    const banned = go(nowhere, { kind: 'group-settings', groupId: 'crew', section: 'banned' }, moderator);
    expect(banned.place).toMatchObject({ section: 'banned' });
    const demoted = update(banned, roster);
    expect(demoted.place).toEqual({ kind: 'group-settings', groupId: 'crew', section: 'overview' });
    expect(demoted).not.toHaveProperty('loss');
  });

  it('checks a target against the roster before going there', () => {
    expect(go(nowhere, conversation('deleted')).place).toEqual(conversation('general'));
    expect(go(nowhere, conversation('general', 'gone')).place).toEqual({ kind: 'none' });
    expect(go(nowhere, { kind: 'direct', groupId: 'crew' }).place).toEqual({ kind: 'none' });
    expect(go(nowhere, { kind: 'group-settings', groupId: 'dm', section: 'overview' }).place).toEqual({ kind: 'none' });
    expect(go(nowhere, { kind: 'group', groupId: 'crew' }).place).toEqual(conversation('general'));
    const before = go(go(nowhere, conversation('plans')), { kind: 'add' });
    expect(visit(before, before.visit - 1, [group('crew', [channel('general')])]).place).toEqual(conversation('general'));
  });

  it('returns from a call that ended to the visit before it', () => {
    const over = (places: Places, groups = roster) => placeTransition(places, { kind: 'callOver', groupId: 'work', groups, code: me });
    const talking = go(go(nowhere, conversation('plans')), { kind: 'call' });
    expect(over(talking)).toMatchObject({ place: conversation('plans'), visit: talking.visit });
    // With nowhere to return to, the group of the call will do.
    expect(over(go(nowhere, { kind: 'call' })).place).toEqual({ kind: 'group', groupId: 'work' });
    expect(over(go(nowhere, { kind: 'call' }), [direct]).place).toEqual({ kind: 'none' });
    const elsewhere = go(talking, conversation('general'));
    expect(over(elsewhere)).toBe(elsewhere);
  });

  it('offers only the sections that a role can use', () => {
    expect(sectionsFor(group('crew'), me)).not.toContain('banned');
    for (const role of ['owner', 'moderator'] as const) {
      expect(sectionsFor(group('crew', [], role), me)).toEqual(expect.arrayContaining(['invitations', 'banned']));
    }
  });

  it('looks at an invitation until the user goes elsewhere', () => {
    const invitation = (code: string): Place => ({ kind: 'invitation', code });
    const looking = go(go(nowhere, conversation('plans')), invitation('a'));
    // It belongs to no group, so no change of the groups takes it away.
    const alone = update(looking, []);
    expect(alone.place).toEqual(invitation('a'));
    expect(alone).not.toHaveProperty('loss');
    expect(looking.recent).toEqual([conversation('plans')]);
    const another = go(looking, invitation('b'));
    expect(another.place).toEqual(invitation('b'));
    expect(visit(another, looking.visit).place).toEqual(invitation('a'));
    expect(samePlace(invitation('a'), invitation('b'))).toBe(false);
    expect(samePlace(invitation('a'), invitation('a'))).toBe(true);
    expect(JSON.stringify(placeTransition(another, { kind: 'clear' }))).not.toContain('invitation');
  });

  it('compares and clears places', () => {
    expect(samePlace(conversation('a'), conversation('a'))).toBe(true);
    expect(samePlace(conversation('a'), conversation('b'))).toBe(false);
    expect(samePlace({ kind: 'call' }, { kind: 'call' })).toBe(true);
    expect(samePlace({ kind: 'direct', groupId: 'a' }, { kind: 'direct', groupId: 'b' })).toBe(false);
    const settings = { kind: 'group-settings', groupId: 'crew', section: 'overview' } as const;
    expect(samePlace(settings, { ...settings, section: 'banned' })).toBe(false);
    expect(placeTransition(go(nowhere, conversation('general')), { kind: 'clear' })).toBe(nowhere);
  });
});
