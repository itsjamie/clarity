import { dan, direct, group, mara, member, text, voice, you } from '@/testing/groups-server';
import type { Destination } from '@/features/groups/session/place-machine';
import type { FriendRow } from './friend-rows';
import { isSecret, paletteItems, paletteSections, readPasted, type PaletteSources } from './palette-items';

const kim = 'clr-GGGG-HHHH';
const names: Record<string, string> = { [mara]: 'Mara', [dan]: 'Dan', [kim]: 'Kim' };
const friend = (code: string, more: Partial<FriendRow> = {}): FriendRow =>
  ({ code, name: names[code]!, presence: 'offline', confirmed: true, pinned: false, lastSeenSecondsAgo: null, hosting: null, ...more });
const hosting = (sharingState: 'idle' | 'live' | 'paused', roomId = 'room-1') =>
  ({ roomId, viewerUrl: 'https://example.test/r/' + roomId + '#key', viewerCount: 2, sharingState });

const crew = group({ voiceEnabled: true, channels: [text('t', 'general'), text('p', 'plans', { unread: 2 }), voice('v', 'Lounge')],
  members: [member(you), member(mara, { online: true, voiceChannelId: 'v' }), member(dan)] });
const chat = direct(mara, 'active');

const nothing: PaletteSources = { you, identity: 'ready', roster: [], recent: [], channels: {}, friends: [], requests: 0, nameOf: code => names[code] ?? code, presenceOf: () => 'none', call: { kind: 'none' } };
const everything: PaletteSources = { ...nothing, roster: [crew, chat], friends: [friend(mara), friend(dan)] };
const opening = (sources: PaletteSources, here?: string) => Object.fromEntries(paletteSections(paletteItems(sources), '', { ...sources, ...(here && { here }) })
  .map(({ title, items }) => [title, items.map(item => item.label)]));
const typed = (query: string, sources: PaletteSources) => {
  const [section, ...more] = paletteSections(paletteItems(sources), query, sources);
  expect(more).toEqual([]);
  return section!.items;
};
const labels = (query: string, sources = everything) => typed(query, sources).map(item => item.label);

describe('Before anything is typed', () => {
  it('shows where you were, then what is new, then people, what goes on, and what you can do', () => {
    const recent: Destination[] = [{ kind: 'conversation', groupId: 'g', channelId: 't' }, { kind: 'direct', groupId: chat.id }];
    const sources = { ...everything, recent, friends: [friend(mara), friend(dan), friend(kim, { presence: 'online', hosting: hosting('live') })] };
    expect(opening(sources)).toEqual({
      Recent: ['general', 'Mara'], Unread: ['plans'], People: ['Kim', 'Dan'], 'Happening now': ['Join Kim’s room', 'Join Lounge'],
      Actions: ['Create a room', 'Join with a link or code', 'Add a friend', 'Add a group', 'Settings'],
    });
    // Nobody searches for the place they are at.
    expect(opening(sources, 'person:' + mara).Recent).toEqual(['general']);
  });

  it('has your groups while you have not been anywhere yet', () => {
    const books = group({ id: 'b', name: 'Book club', channels: [text('u', 'general')] });
    const sources = { ...nothing, roster: [crew, books, chat] };
    expect(opening(sources)).toMatchObject({ Unread: ['plans'], Groups: ['Weekend crew', 'Book club'], People: ['Mara'] });
    // The one on screen would lead nowhere.
    expect(opening({ ...sources, recent: [{ kind: 'conversation', groupId: 'b', channelId: 'u' }] }, 'channel:b/u').Groups).toEqual(['Weekend crew']);
    expect(opening({ ...sources, recent: [{ kind: 'direct', groupId: chat.id }] })).not.toHaveProperty('Groups');
  });

  it('has the commands when there is nothing else', () => {
    expect(Object.keys(opening(nothing))).toEqual(['Actions']);
  });

  it('puts what is for you before the rest of what is new', () => {
    const busy = { ...crew, channels: [text('a', 'films', { unread: 9 }), text('b', 'plans', { unread: 3, mentions: 1 }), text('c', 'music', { unread: 4, notificationMode: 'muted' })] };
    const sources = { ...nothing, roster: [busy, direct(mara, 'incoming')], requests: 2 };
    const [unread] = paletteSections(paletteItems(sources), '', sources);
    // Off means that it counts beside its bell, and calls nobody.
    const [music] = typed('music', sources);
    expect(music).toMatchObject({ label: 'music', muted: { unread: 4 } });
    expect(music).not.toHaveProperty('mark');
    expect(unread!.items.map(({ label, context, mark }) => [label, context, mark])).toEqual([
      ['plans', 'Weekend crew', { count: 1, kind: 'mention' }], ['Mara', 'Message request', { count: 1, kind: 'request' }],
      ['Friends', 'Friend requests', { count: 2, kind: 'request' }], ['films', 'Weekend crew', { count: 9, kind: 'unread' }],
    ]);
  });

  it('stays short, and finds the rest by typing', () => {
    const many = group({ channels: Array.from({ length: 20 }, (_, index) => text('c' + index, 'topic ' + index, { unread: 1 })) });
    const sources = { ...nothing, roster: [many], friends: Array.from({ length: 15 }, (_, index) => friend('clr-' + index, { name: 'Friend ' + index })) };
    expect(opening(sources)).toMatchObject({ Unread: { length: 6 }, People: { length: 5 } });
    expect(labels('#topic 19', sources)).toEqual(['topic 19']);
    expect(labels('devices', sources)).toEqual(['Linked devices']);
  });
});

describe('People', () => {
  it('have one row each, whether a friend, a conversation or both', () => {
    const sources = { ...everything, roster: [crew, direct(mara, 'archived', { id: 'old' }), chat, direct(kim, 'outgoing')], friends: [friend(mara), friend(dan), friend(kim)] };
    const people = paletteItems(sources).filter(item => item.code);
    expect(people.map(({ label, context }) => [label, context])).toEqual([['Mara', 'Direct message'], ['Kim', 'Waiting for an answer'], ['Dan', 'Friend']]);
    expect(people[0]!.action).toEqual({ kind: 'place', place: { kind: 'direct', groupId: chat.id } });
    expect(people[2]!.action).toEqual({ kind: 'person', code: dan });
  });

  it('who did not answer yet say how far your request is', () => {
    const sources = { ...nothing, friends: [friend(mara, { confirmed: false }), friend(dan, { confirmed: false, unsent: true })] };
    expect(paletteItems(sources).filter(item => item.code).map(({ label, context }) => [label, context]))
      .toEqual([['Mara', 'Waiting for an answer'], ['Dan', 'Not sent yet']]);
  });

  it('are found by their friend code too', () => {
    expect(labels(dan)).toEqual(['Dan']);
    expect(readPasted(dan, everything)).toBeUndefined();
  });
});

describe('Places', () => {
  it('put what you opened last first, then what is unread', () => {
    const recent: Destination[] = [{ kind: 'direct', groupId: chat.id }];
    expect(paletteItems({ ...everything, recent }).slice(0, 3).map(({ label, mark }) => [label, mark?.count])).toEqual([['Mara', undefined], ['plans', 2], ['general', undefined]]);
  });

  it('of the group you were in last come before those of other groups', () => {
    const books = group({ id: 'b', name: 'Book club', voiceEnabled: true, channels: [text('u', 'general'), voice('w', 'Lounge')] });
    const sources = { ...nothing, roster: [crew, books] };
    const lounges = (recent: Destination[]) => typed('lounge', { ...sources, recent }).map(item => item.context);
    expect(lounges([])).toEqual(['Weekend crew, 1 here', 'Book club']);
    expect(lounges([{ kind: 'conversation', groupId: 'b', channelId: 'u' }])).toEqual(['Book club', 'Weekend crew, 1 here']);
  });

  it('are named by their group and channel, so an update cannot change what a result opens', () => {
    const before = paletteItems(everything);
    const after = paletteItems({ ...everything, roster: [{ ...chat, channels: [text('messages', 'messages', { unread: 1 })] }, crew] });
    const action = (items: typeof before, id: string) => items.find(item => item.id === id)!.action;
    for (const { id } of before) expect(action(after, id)).toEqual(action(before, id));
    expect(new Set(before.map(item => item.id)).size).toBe(before.length);
  });

  it('say which group they belong to, and a group opens where you were in it', () => {
    expect(typed('weekend', { ...everything, channels: { g: { kind: 'text', id: 'p' } } }).map(({ label, context }) => [label, context])).toEqual([
      ['Weekend crew', 'Group'], ['Weekend crew settings', 'Group'], ['plans', 'Weekend crew'], ['general', 'Weekend crew'], ['Join Lounge', 'Weekend crew, 1 here'],
    ]);
    expect(typed('weekend crew', { ...everything, channels: { g: { kind: 'text', id: 'p' } } })[0]!.action).toEqual({ kind: 'place', place: { kind: 'conversation', groupId: 'g', channelId: 'p' } });
    expect(labels('no such thing')).toEqual([]);
  });

  it('offer a call to join, the one you are in to look at, and none where the server has none', () => {
    const lounge = (sources: PaletteSources) => typed('lounge', sources).map(({ label, context, live }) => [label, context, live]);
    expect(lounge(everything)).toEqual([['Join Lounge', 'Weekend crew, 1 here', true]]);
    const call = { kind: 'connected', groupId: 'g', channelId: 'v' } as const;
    expect(lounge({ ...everything, call })).toEqual([['Lounge', 'Weekend crew, 2 here', true], ['Go to the call', 'Lounge, Weekend crew', true]]);
    expect(opening({ ...everything, call })['Happening now']).toBeUndefined();
    expect(lounge({ ...everything, roster: [{ ...crew, voiceEnabled: false }] })).toEqual([]);
  });
});

it('adds a row for each open room and says what goes on there', () => {
  const sources = { ...nothing, friends: [friend(mara, { hosting: hosting('live') }), friend(dan, { hosting: hosting('idle', 'room-2') })] };
  const rooms = (from: PaletteSources) => typed('room', from).filter(item => item.action.kind === 'room').map(({ label, context }) => [label, context]);
  expect(rooms(sources)).toEqual([['Join Mara’s room', 'Sharing, 3 here'], ['Join Dan’s room', 'Not sharing, 3 here']]);
  // The one on screen needs no way to it.
  expect(rooms({ ...sources, room: { id: 'room-2' } })).toEqual([['Join Mara’s room', 'Sharing, 3 here']]);
});

describe('Actions', () => {
  const ids = (sources: PaletteSources) => paletteItems(sources).filter(item => item.part === 'action').map(item => item.id);

  it('offer the theatre toggle and the way back to groups only inside a room, and no places there', () => {
    const inside = paletteItems({ ...everything, room: { id: 'room-1' } });
    expect(inside.map(item => item.id)).toEqual(expect.arrayContaining(['toggle-theatre', 'open-groups']));
    expect(inside.filter(item => ['place', 'person', 'voice'].includes(item.action.kind))).toEqual([]);
    expect(ids(everything)).not.toContain('toggle-theatre');
    expect(ids(everything)).not.toContain('open-groups');
  });

  it('offer friends and groups only to somebody who can have them', () => {
    const offered = (identity: PaletteSources['identity'], more: Partial<PaletteSources> = {}) =>
      paletteItems({ ...nothing, you: '', identity, ...more }).map(item => item.label);
    const room = { room: { id: 'room-1' } };
    // No key, no friends: only rooms, and the settings for them.
    expect(offered('unsupported')).toEqual(['Create a room', 'Join with a link or code', 'Settings', 'Screen sharing', 'Server and network']);
    expect(offered('unsupported', room)).toEqual(['Toggle theatre', ...offered('unsupported')]);
    // The way there gives you a key, but nobody has to leave a room for it.
    expect(offered('absent')).toEqual(expect.arrayContaining(['Add a friend', 'Add a group', 'Home', 'Friends']));
    expect(offered('absent', room)).not.toContain('Add a friend');
    expect(offered('ready', room)).toContain('Add a friend');
  });

  it('show their shortcuts, but not the one the browser keeps', () => {
    expect(Object.fromEntries(paletteItems(nothing).filter(item => item.part === 'action').map(item => [item.id, item.keys]))).toEqual({
      'create-room': undefined, 'join-link': undefined, 'add-friend': 'Ctrl Shift A', 'add-group': undefined, settings: 'Ctrl ,',
    });
  });

  it('control the call only during a call, by what they do next', () => {
    const call = { kind: 'connected', groupId: 'g', channelId: 'v' } as const;
    const controls = (own?: PaletteSources['controls']) => paletteItems({ ...everything, call, ...(own && { controls: own }) }).filter(item => item.part === 'action')
      .map(item => item.label).slice(0, -5);
    expect(ids(everything)).not.toContain('leave-call');
    expect(controls()).toEqual(['Go to the call', 'Leave call']);
    expect(controls({ microphone: 'off', deafened: false, share: 'off' })).toEqual(['Go to the call', 'Unmute', 'Deafen', 'Share screen', 'Leave call']);
    expect(controls({ microphone: 'on', deafened: false, share: 'on' })).toEqual(['Go to the call', 'Mute', 'Deafen', 'Stop sharing', 'Leave call']);
    // The talk key opens the microphone, and this phone can't share.
    expect(controls({ deafened: true })).toEqual(['Go to the call', 'Undeafen', 'Leave call']);
  });
});

describe('Something pasted', () => {
  const read = (query: string, sources: PaletteSources = nothing, asked = false) => {
    const pasted = readPasted(query, sources, asked);
    return pasted?.kind === 'item' ? [pasted.item.label, pasted.item.context, pasted.item.action.kind] : pasted?.kind;
  };
  const code = '0123456789abcdef'.repeat(2);
  const device = 'K7QM4RTX9P';
  const here = 'http://localhost:3000';

  it('is a link to a room, here or on another server', () => {
    expect(read(' http://localhost:3000/r/ABCDEFGH?access=public#key ')).toEqual(['Join this room', 'Room link', 'room']);
    expect(read('https://elsewhere.test/r/ABCDEFGH#key')).toEqual(['Join this room', 'On elsewhere.test', 'room']);
  });

  it('is a link that lost its end, or that leads elsewhere', () => {
    for (const link of [here + '/r/ABCDEFGH?access=public', here + '/r/ABCDEFGH#', here + '/join#' + code.slice(1), here + '/link', 'https://elsewhere.test/', 'https://']) {
      expect(read(link)).toBe('broken-link');
    }
  });

  it('is an invitation into a group, as a link or as its bare code', () => {
    for (const text of [code, here + '/join#' + code]) {
      expect(readPasted(text, nothing)).toMatchObject({ item: { label: 'Review this invitation', context: 'Group', action: { kind: 'invitation', code } } });
    }
  });

  it('is a link for this device or the code as the other one shows it, and any other way only where a code is asked for', () => {
    const link = { item: { label: 'Link this browser', context: 'Device code', action: { kind: 'device-link', code: device } } };
    for (const text of [here + '/link#K7QM4-RTX9P', ' K7QM4-RTX9P ']) expect(readPasted(text, nothing)).toMatchObject(link);
    for (const text of ['k7qm4 rtx9p', device]) {
      expect(readPasted(text, nothing, true)).toMatchObject(link);
      // Ten letters can be the name of a channel.
      expect(read(text)).toBeUndefined();
    }
    expect(read('green-check')).toBeUndefined();
  });

  it('opens a link on the server it is for', () => {
    const url = 'https://elsewhere.test/join#' + code;
    expect(readPasted(url, nothing)).toMatchObject({ item: { label: 'Open this invitation', context: 'On elsewhere.test', action: { kind: 'elsewhere', url } } });
    expect(read('https://elsewhere.test/link#' + device)).toEqual(['Open this link', 'On elsewhere.test', 'elsewhere']);
  });

  it('takes nobody out of a room', () => {
    const inRoom = { ...nothing, room: { id: 'room-1' } };
    for (const text of [code, here + '/link#' + device, 'K7QM4-RTX9P', 'https://elsewhere.test/join#' + code]) expect(read(text, inRoom)).toBe('leave-first');
    expect(read(device, inRoom, true)).toBe('leave-first');
  });

  it('is the friend code of someone new, or your own', () => {
    expect(read('CLR-cccc dddd')).toEqual(['Add ' + mara, 'Friend code', 'add-friend']);
    expect(read(you)).toBe('own-code');
    // A word of eight letters is no code.
    expect(read('birthday')).toBeUndefined();
    const inRoom = { ...nothing, room: { id: 'room-1' } };
    expect(read(mara, inRoom)).toEqual(['Add ' + mara, 'Friend code', 'add-friend']);
    expect(read(mara, { ...inRoom, you: '', identity: 'absent' })).toBeUndefined();
  });

  it('stays off the screen when it lets someone in', () => {
    for (const text of [code, 'https://example.test/r/ABCDEFGH#key', here + '/link#' + device, 'http://exa']) expect(isSecret(text)).toBe(true);
    for (const text of [mara, 'https', 'general', device]) expect(isSecret(text)).toBe(false);
  });

  it('stays off the screen from its first letters where a link is asked for, but not a short code', () => {
    for (const text of ['http:', 'example.test/', code.slice(0, 15)]) expect(isSecret(text, true)).toBe(true);
    for (const text of ['', 'k7qm4', 'K7QM4-RTX9P', 'K7QM4 RTX9P']) expect(isSecret(text, true)).toBe(false);
  });
});
