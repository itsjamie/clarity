import type { GroupRole, GroupSnapshot } from '@/generated/protocol';
import { addsFirstGroup, alreadySelected, arrival, entrance, nowhere, placeTransition, samePlace, sectionsFor, type Place, type Places } from './place-machine';

const me = 'clr-me';
const channel = (id: string, kind: 'text' | 'voice' = 'text') => ({ id, kind, name: id + ' name' });
const group = (id: string, channels = [channel('general'), channel('plans')], role: GroupRole = 'member'): GroupSnapshot => ({
  id, name: id + ' group', channels, bans: [], invites: [], showPresence: false,
  members: [{ code: me, role, blocked: false, online: true }],
});
const direct: GroupSnapshot = { ...group('dm'), direct: { peer: 'clr-mara', state: 'active' } };
const roster = [group('crew'), group('work', [channel('lobby', 'voice')]), direct];
const conversation = (channelId: string, groupId = 'crew'): Place => ({ kind: 'conversation', groupId, channelId });
const voice = (channelId: string, groupId = 'crew') => ({ kind: 'voice', groupId, channelId } as const);

let last = 0;
const go = (places: Places, place: Place, groups = roster) =>
  placeTransition(places, { kind: 'go', place, visit: ++last, groups, code: me });
const visit = (places: Places, number: number, groups = roster) =>
  placeTransition(places, { kind: 'visit', visit: number, groups, code: me });
const update = (places: Places, groups: GroupSnapshot[], shown = true) =>
  placeTransition(places, { kind: 'roster', groups, code: me, shown });

describe('where the user is in groups', () => {
  it('opens the last valid selection, then the first text channel, then the first voice channel', () => {
    expect(entrance(roster[0]!)).toEqual(conversation('general'));
    expect(entrance(roster[0]!, channel('plans'))).toEqual(conversation('plans'));
    expect(entrance(roster[0]!, channel('deleted'))).toEqual(conversation('general'));
    expect(entrance(roster[1]!)).toEqual(voice('lobby', 'work'));
    expect(entrance(group('crew', []))).toEqual({ kind: 'group', groupId: 'crew' });
    expect(entrance(direct)).toEqual({ kind: 'direct', groupId: 'dm' });
    const places = go(go(nowhere, conversation('plans')), { kind: 'add' });
    expect(places.channels).toEqual({ crew: { id: 'plans', kind: 'text' } });
  });

  it('restores independent channel choices without reviving private pages or history', () => {
    const groups = [group('crew', [channel('a', 'voice'), channel('news'), channel('b', 'voice')]), roster[1]!];
    const first = go(go(nowhere, voice('b'), groups), voice('lobby', 'work'), groups);
    const saved = go(first, { kind: 'invitation', code: 'secret' }, groups);
    const restored = placeTransition(saved, { kind: 'restore', channels: saved.channels });
    expect(restored).toEqual({ ...nowhere, channels: first.channels });
    expect(arrival(restored, groups)).toEqual(voice('b'));
    expect(samePlace(voice('a'), voice('b'))).toBe(false);
    expect(samePlace(voice('a'), conversation('a'))).toBe(false);
    // The group can be left and rejoined. A channel that changed kind is gone.
    const back = update(update(restored, []), groups);
    expect(back.channels).toEqual(first.channels);
    const changed = update(back, [group('crew', [channel('a', 'voice'), channel('news'), channel('b')])]);
    expect(changed.channels.crew).toBeUndefined();
    expect(arrival(changed, groups)).toEqual(conversation('news'));
    expect(entrance(groups[0]!, channel('b', 'text'))).toEqual(conversation('news'));
    expect(entrance(groups[0]!, channel('b', 'voice'))).toEqual(voice('b'));
  });

  it('keeps the selected voice channel when a call ends, and ignores a different call ending', () => {
    const groups = [group('crew', [channel('general'), channel('plans'), channel('a', 'voice'), channel('b', 'voice')])];
    const talking = go(go(nowhere, conversation('plans'), groups), voice('b'), groups);
    const over = (channelId: string) => placeTransition(talking, { kind: 'callOver', groupId: 'crew', channelId, groups, code: me });
    expect(over('a')).toBe(talking);
    expect(over('b').place).toEqual(conversation('plans'));
    expect(arrival(over('b'), groups)).toEqual(voice('b'));
    expect(alreadySelected(talking, voice('b'))).toBe(true);
    expect(alreadySelected(talking, conversation('plans'))).toBe(false);
    expect(alreadySelected(over('b'), conversation('plans'))).toBe(false);
    expect(alreadySelected(go(over('b'), conversation('plans'), groups), conversation('plans'))).toBe(true);
    const tried = go(talking, voice('b'), groups);
    expect(placeTransition(tried, { kind: 'callOver', groupId: 'crew', channelId: 'b', groups, code: me }).place).toEqual(conversation('plans'));
    expect(go(over('b'), conversation('general'), groups).channels.crew).toEqual({ kind: 'text', id: 'general' });
    const lost = update(talking, [group('crew', [channel('a', 'voice'), channel('general')])]);
    expect(lost).toMatchObject({ place: conversation('general'), loss: { kind: 'channel', name: 'b name' } });
    const onlyVoice = update(talking, [group('crew', [channel('a', 'voice')])]);
    expect(onlyVoice.place).toEqual(voice('a'));
    expect(update(onlyVoice, [group('crew', [])]).place).toEqual({ kind: 'group', groupId: 'crew' });
    const removed = (channelId: string) => placeTransition(talking, {
      kind: 'roster', groups: [], code: me, shown: true, call: { groupId: 'crew', channelId },
    });
    expect(removed('b').place).toEqual({ kind: 'call' });
    expect(removed('b').loss).toBeUndefined();
    expect(removed('a').place).toEqual({ kind: 'none' });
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
    expect(arrival(places, [roster[1]!])).toEqual(voice('lobby', 'work'));
  });

  it('keeps the chat beside a call after it drops out of recent conversations', () => {
    const groups = [group('crew', [channel('a'), channel('b'), channel('lounge', 'voice')]),
      ...Array.from({ length: 6 }, (_, i) => group(String(i)))];
    let places = placeTransition(nowhere, { kind: 'restore', channels: { crew: { kind: 'text', id: 'b' } } });
    places = go(places, voice('lounge'), groups);
    expect(places.chats.crew).toBe('b');
    places = go(go(places, conversation('b'), groups), voice('lounge'), groups);
    for (const other of groups.slice(1)) places = go(places, conversation('general', other.id), groups);
    expect(places.recent).not.toContainEqual(conversation('b'));
    expect(places.chats.crew).toBe('b');
    expect(places.channels.crew).toEqual({ kind: 'voice', id: 'lounge' });
    expect(update(places, roster).chats.crew).toBeUndefined();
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
    const empty = go(nowhere, { kind: 'group', groupId: 'work' }, [group('work', [])]);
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
    expect(over(go(nowhere, { kind: 'call' })).place).toEqual(voice('lobby', 'work'));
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
