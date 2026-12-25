import type { IconName } from '@/components/ui/icon';
import { callsNow } from '@/features/groups/calls';
import { attention, directRows, markOf } from '@/features/groups/notifications';
import { callTarget, inCall, type Call } from '@/features/groups/session/call-state';
import { entrance, groupOf, type Destination, type Place, type Places } from '@/features/groups/session/place-machine';
import type { VoiceTarget } from '@/features/groups/session/voice-session-machine';
import { settingsFor } from '@/features/settings/sections';
import type { GroupChannel, GroupSnapshot } from '@/generated/protocol';
import { normalizeFriendCode } from '@/lib/identity/friend-code';
import type { IdentityStatus } from '@/lib/identity/identity-machine';
import { deviceCode, shownDeviceCode } from '@/lib/rooms/app-link';
import { readPastedLink } from '@/lib/rooms/pasted-link';
import { requestWords, roomWords, type FriendRow } from './friend-rows';
import { found, type Findable } from './palette-search';
import { shortcutKeys } from './shortcut-keys';

export type PaletteAction =
  | { kind: 'create-room' | 'join-link' | 'toggle-theatre' | 'open-groups' | 'open-call' | 'share-screen' | 'stop-sharing' | 'leave-call' }
  | { kind: 'mute' | 'deafen'; on: boolean }
  /** With the code of someone, when it was pasted. */
  | { kind: 'add-friend'; code?: string }
  /** What a link of this server brings: a group, or the groups of another device. */
  | { kind: 'invitation' | 'device-link'; code: string }
  /** A link of another server. */
  | { kind: 'elsewhere'; url: string }
  | { kind: 'place'; place: Place }
  /** Someone to write to. */
  | { kind: 'person'; code: string }
  | { kind: 'voice'; target: VoiceTarget }
  | { kind: 'room'; url: string }
  | { kind: 'page'; path: string };

export interface PaletteItem {
  /** Names what it stands for, so it stays the same while results move. */
  id: string;
  /** Where it stands before anything is typed. Without a part it has to be typed. */
  part?: 'group' | 'person' | 'now' | 'action';
  icon: IconName;
  /** Someone's picture stands in for the icon. */
  presence?: FriendRow['presence'];
  /** Something goes on there right now. */
  live?: boolean;
  label: string;
  /** Which of several it is, or what it is, such as "Weekend crew". */
  context?: string;
  /** Keys that do the same, in the words of the kit. */
  keys?: string;
  /** What is new there, unless its notifications are off. */
  mark?: { count: number; kind: ReturnType<typeof markOf>['kind'] | 'request' };
  /** The conversation, when its notifications are off. */
  muted?: GroupChannel;
  /** The friend code of a person. */
  code?: string;
  also?: Findable['also'];
  action: PaletteAction;
}

export interface PaletteSources {
  /** The friend code of this account. */
  you: string;
  identity: IdentityStatus;
  roster: GroupSnapshot[];
  recent: readonly Destination[];
  channels: Places['channels'];
  friends: readonly FriendRow[];
  /** How many people want to be friends. */
  requests: number;
  nameOf: (code: string) => string;
  presenceOf: (code: string) => FriendRow['presence'];
  /** The connection is lost, so nobody knows who else is in a call. */
  stale?: boolean;
  call: Call;
  /** The sound and the screen of the call, once it has them. The microphone is
   * missing while something else decides about it, and the share where this
   * device can't. */
  controls?: { deafened: boolean; microphone?: 'on' | 'off'; share?: 'on' | 'off' };
  /** A room uses the page for itself, so its search has no places to go to. */
  room?: { id: string };
  /** A phone can open the explanation of sharing, but can only watch. */
  watchOnly?: boolean;
}

/** Everything to find and do, with the last visited places first, then those
 * with something new, and then the rest of the group you were in last. */
export function paletteItems(sources: PaletteSources): PaletteItem[] {
  const { room, roster, recent } = sources;
  const items = room ? [...rooms(sources), ...actions(sources)]
    : [...textChannels(sources), ...people(sources), ...groups(sources), ...rooms(sources), ...voiceChannels(sources), ...actions(sources)];
  const visited = recent.map(place => placeId(place, roster));
  const last = recent[0]?.groupId;
  const near = ({ action }: PaletteItem) => (action.kind === 'place' ? groupOf(action.place) : action.kind === 'voice' ? action.target.groupId : undefined) === last;
  const rank = (item: PaletteItem) => {
    const at = visited.indexOf(item.id);
    return at >= 0 ? at : visited.length + (item.mark ? 0 : last && near(item) ? 1 : 2);
  };
  return items.sort((a, b) => rank(a) - rank(b));
}

/** The item of a conversation. */
export function placeId(place: Place, roster: readonly GroupSnapshot[]): string | undefined {
  if (place.kind === 'conversation') return channelId(place.groupId, place.channelId);
  const peer = place.kind === 'direct' && roster.find(group => group.id === place.groupId)?.direct?.peer;
  return peer ? 'person:' + peer : undefined;
}

const channelId = (groupId: string, id: string) => 'channel:' + groupId + '/' + id;

/** Marks the conversations that Home counts as unread, and the muted ones. */
function marks(roster: GroupSnapshot[]) {
  const unread = new Set(attention(roster).map(item => item.channel));
  return (channel: GroupChannel | undefined, direct = false): Pick<PaletteItem, 'mark' | 'muted'> =>
    channel?.notificationMode === 'muted' ? { muted: channel } : channel && unread.has(channel) ? { mark: markOf(channel, direct) } : {};
}

function textChannels({ roster }: PaletteSources): PaletteItem[] {
  const markOn = marks(roster);
  return roster.filter(group => !group.direct).flatMap(group => group.channels.filter(channel => channel.kind === 'text').map((channel): PaletteItem => ({
    id: channelId(group.id, channel.id), icon: 'hash', label: channel.name, context: group.name, ...markOn(channel),
    action: { kind: 'place', place: { kind: 'conversation', groupId: group.id, channelId: channel.id } },
  })));
}

const states = { incoming: 'Message request', outgoing: 'Waiting for an answer', active: 'Direct message', archived: 'Ended' } as const;

/** One item for each person, whether a friend, a direct message or both. */
function people({ roster, friends, nameOf, presenceOf }: PaletteSources): PaletteItem[] {
  const markOn = marks(roster);
  const seen = new Set<string>();
  const directs = directRows(roster).flatMap((group): PaletteItem[] => {
    const { peer, state } = group.direct!;
    // A conversation that ended gives way to the one that goes on.
    if (seen.has(peer)) return [];
    seen.add(peer);
    return [{
      id: 'person:' + peer, code: peer, icon: 'person', label: nameOf(peer), context: states[state],
      presence: state === 'active' ? presenceOf(peer) : 'none', part: state === 'active' ? 'person' : undefined,
      ...(state === 'incoming' ? { mark: { count: 1, kind: 'request' } } : markOn(group.channels.find(item => item.kind === 'text'), true)),
      action: { kind: 'place', place: { kind: 'direct', groupId: group.id } },
    }];
  });
  return [...directs, ...friends.filter(({ code }) => !seen.has(code)).map((friend): PaletteItem => ({
    id: 'person:' + friend.code, code: friend.code, icon: 'person', label: friend.name, context: friend.confirmed ? 'Friend' : requestWords(friend),
    presence: friend.presence, part: friend.confirmed ? 'person' : undefined, action: { kind: 'person', code: friend.code },
  }))];
}

function groups({ roster, channels }: PaletteSources): PaletteItem[] {
  const own = roster.filter(group => !group.direct);
  return [
    ...own.map((group): PaletteItem => ({ id: 'group:' + group.id, part: 'group', icon: 'people', label: group.name, context: 'Group',
      action: { kind: 'place', place: entrance(group, channels[group.id]) } })),
    ...own.map((group): PaletteItem => ({ id: 'group-settings:' + group.id, icon: 'settings', label: group.name + ' settings', context: 'Group',
      action: { kind: 'place', place: { kind: 'group-settings', groupId: group.id, section: 'overview' } } })),
  ];
}

/** The ones to join, and the one you are in. */
function voiceChannels({ roster, you, call, stale }: PaletteSources): PaletteItem[] {
  const calls = stale ? [] : callsNow(roster, you, { kind: 'none' });
  return roster.filter(group => !group.direct && group.voiceEnabled).flatMap(group => group.channels.filter(channel => channel.kind === 'voice').map((channel): PaletteItem => {
    const target = { groupId: group.id, channelId: channel.id };
    const yours = inCall(call, target);
    const others = calls.find(item => item.group === group && item.channel === channel)?.people.length ?? 0;
    const here = others + Number(yours);
    return {
      id: channelId(group.id, channel.id), icon: 'speaker', live: here > 0, label: yours ? channel.name : 'Join ' + channel.name,
      context: group.name + (here > 0 ? ', ' + here + ' here' : ''), part: others > 0 && !yours ? 'now' : undefined, action: { kind: 'voice', target },
    };
  }));
}

function rooms({ friends, room }: PaletteSources): PaletteItem[] {
  return friends.flatMap(({ code, name, hosting }): PaletteItem[] => hosting && hosting.roomId !== room?.id ? [{
    id: 'room:' + code, icon: 'monitor', live: true, part: 'now', label: 'Join ' + name + '’s room', context: roomWords(hosting), action: { kind: 'room', url: hosting.viewerUrl },
  }] : []);
}

/** A browser that can't keep an identity has rooms and their settings, and nobody to find. */
export const roomsOnly = ({ identity }: Pick<PaletteSources, 'identity'>) => identity === 'unsupported';

/** Without an identity the way to Friends gives you one, but nobody has to leave a room for it. */
const addsFriends = ({ identity, room }: Pick<PaletteSources, 'identity' | 'room'>) => identity === 'ready' || !room;

function actions(sources: PaletteSources): PaletteItem[] {
  const { identity, roster, call, controls, room, requests } = sources;
  const alone = roomsOnly(sources);
  const target = callTarget(call);
  const group = roster.find(item => item.id === target?.groupId);
  const channel = group?.channels.find(item => item.id === target?.channelId);
  const items: PaletteItem[] = [
    ...(target ? [
      { id: 'open-call', icon: 'speaker', live: true, label: 'Go to the call', context: channel && channel.name + ', ' + group!.name, action: { kind: 'open-call' } },
      ...(controls ? inCallActions(controls) : []),
      { id: 'leave-call', icon: 'leave-call', label: 'Leave call', action: { kind: 'leave-call' } },
    ] satisfies PaletteItem[] : []),
    ...(room ? [
      { id: 'toggle-theatre', icon: 'theatre', label: 'Toggle theatre', keys: 'T', action: { kind: 'toggle-theatre' } },
      ...(alone ? [] : [{ id: 'open-groups', icon: 'chat', label: 'Open groups', action: { kind: 'open-groups' } }] satisfies PaletteItem[]),
    ] satisfies PaletteItem[] : []),
    { id: 'create-room', icon: 'share-screen', label: 'Create a room', also: 'share your screen', keys: shortcutKeys('create-room'), action: { kind: 'create-room' } },
    { id: 'join-link', icon: 'link', label: 'Join with a link or code', action: { kind: 'join-link' } },
    ...(!alone && addsFriends(sources) ? [{ id: 'add-friend', icon: 'person-add', label: 'Add a friend', keys: shortcutKeys('add-friend'), action: { kind: 'add-friend' } }] satisfies PaletteItem[] : []),
    ...(alone || room ? [] : [{ id: 'add-group', icon: 'plus', label: 'Add a group', action: { kind: 'place', place: { kind: 'add' } } }] satisfies PaletteItem[]),
    { id: 'settings', icon: 'settings', label: 'Settings', keys: shortcutKeys('settings'), action: { kind: 'page', path: '/settings' } },
  ];
  return [
    ...items.map((item): PaletteItem => sources.watchOnly && item.action.kind === 'create-room'
      ? { ...item, context: 'Requires a computer', keys: undefined }
      : { ...item, part: 'action' }),
    ...(alone ? [] : [
      { id: 'home', icon: 'home', label: 'Home', action: { kind: 'page', path: '/' } },
      { id: 'friends', icon: 'people', label: 'Friends', action: { kind: 'page', path: '/friends' },
        ...(requests > 0 && { context: requests === 1 ? 'Friend request' : 'Friend requests', mark: { count: requests, kind: 'request' } }) },
    ] satisfies PaletteItem[]),
    ...settingsFor(identity).flatMap(group => group.sections).map(({ id, title, icon }): PaletteItem => ({ id: 'settings:' + id, icon, label: title, context: 'Settings', action: { kind: 'page', path: '/settings/' + id } })),
  ];
}

/** Each by what it does next. */
function inCallActions({ microphone, deafened, share }: NonNullable<PaletteSources['controls']>): PaletteItem[] {
  return [
    ...(microphone === 'on' ? [{ id: 'mute', icon: 'mic-off', label: 'Mute', action: { kind: 'mute', on: true } }] satisfies PaletteItem[] : []),
    ...(microphone === 'off' ? [{ id: 'mute', icon: 'mic', label: 'Unmute', action: { kind: 'mute', on: false } }] satisfies PaletteItem[] : []),
    { id: 'deafen', icon: deafened ? 'headphones' : 'headphones-off', label: deafened ? 'Undeafen' : 'Deafen', action: { kind: 'deafen', on: !deafened } },
    ...(share === 'off' ? [{ id: 'share', icon: 'share-screen', label: 'Share screen', action: { kind: 'share-screen' } }] satisfies PaletteItem[] : []),
    ...(share === 'on' ? [{ id: 'share', icon: 'stop-share', label: 'Stop sharing', also: 'share screen', action: { kind: 'stop-sharing' } }] satisfies PaletteItem[] : []),
  ];
}

export interface PaletteSection { title: string; items: PaletteItem[] }

const SHOWN = { recent: 5, unread: 6, groups: 5, people: 5 } as const;

/** What the search shows. Before anything is typed that is where you were, what
 * is new, who and what is there right now, and what you can do. The app forgets
 * where you were when it closes, and then your groups are there instead. Each
 * stands there once, and the place on screen not at all. A query turns it into
 * one list with the best match first and no titles. */
export function paletteSections(items: PaletteItem[], query: string, { recent, roster, here }: { recent: readonly Destination[]; roster: readonly GroupSnapshot[]; here?: string }): PaletteSection[] {
  if (query.trim()) return [{ title: '', items: found(query, items) }];
  const shown = new Set(here && [here]);
  const take = (title: string, wanted: PaletteItem[], most = Infinity) => {
    const fresh = wanted.filter(item => !shown.has(item.id)).slice(0, most);
    fresh.forEach(item => shown.add(item.id));
    return { title, items: fresh };
  };
  const visited = recent.map(place => placeId(place, roster));
  const red = (item: PaletteItem) => Number(item.mark!.kind !== 'unread');
  const last = take('Recent', items.filter(item => visited.includes(item.id)), SHOWN.recent);
  const elsewhere = ({ action }: PaletteItem) => !here || action.kind !== 'place' || placeId(action.place, roster) !== here;
  return [
    last,
    take('Unread', items.filter(item => item.mark).sort((a, b) => red(b) - red(a)), SHOWN.unread),
    take('Groups', last.items.length > 0 ? [] : items.filter(item => item.part === 'group' && elsewhere(item)).map(item => ({ ...item, context: undefined })), SHOWN.groups),
    take('People', items.filter(item => item.part === 'person').sort((a, b) => Number(b.presence === 'online') - Number(a.presence === 'online')), SHOWN.people),
    // Rooms of friends lead, as they do on Home.
    take('Happening now', items.filter(item => item.part === 'now').sort((a, b) => Number(b.action.kind === 'room') - Number(a.action.kind === 'room'))),
    take('Actions', items.filter(item => item.part === 'action')),
  ].filter(section => section.items.length > 0);
}

/** Something that was pasted instead of a name: what it leads to, or why it
 * leads nowhere. */
export type Pasted = { kind: 'item'; item: PaletteItem } | { kind: 'broken-link' | 'leave-first' | 'own-code' };

/** With `asked`, the field is there only for a link or a code. */
export function readPasted(query: string, { you, identity, friends, room }: Pick<PaletteSources, 'you' | 'identity' | 'friends' | 'room'>, asked = false): Pasted | undefined {
  const text = query.trim();
  const item = (icon: IconName, label: string, context: string, action: PaletteAction): Pasted => ({ kind: 'item', item: { id: 'pasted', icon, label, context, action } });
  const link = readPastedLink(text);
  if (link?.kind === 'broken') return { kind: 'broken-link' };
  if (link?.kind === 'room') return item('monitor', 'Join this room', link.host ? 'On ' + link.host : 'Room link', { kind: 'room', url: link.url });
  // Ten letters can be a word that someone looks for, but no word is written
  // the way a device shows its code.
  const typed = deviceCode(text);
  const device = link?.kind === 'device' ? link.code : typed && (asked || text === shownDeviceCode(typed)) ? typed : null;
  if (link || device) {
    // A room has no groups, and nobody should drop out of it by surprise.
    if (room) return { kind: 'leave-first' };
    if (link?.host) return item(link.kind === 'group' ? 'people' : 'device', link.kind === 'group' ? 'Open this invitation' : 'Open this link', 'On ' + link.host, { kind: 'elsewhere', url: link.url });
    return device ? item('device', 'Link this browser', 'Device code', { kind: 'device-link', code: device })
      : item('people', 'Review this invitation', 'Group', { kind: 'invitation', code: link!.code });
  }
  // Any word of eight letters could be a code, so it has to say that it is one.
  const code = /^clr-/iu.test(text) ? normalizeFriendCode(text) : null;
  if (!code || friends.some(friend => friend.code === code) || !addsFriends({ identity, room })) return undefined;
  return code === you ? { kind: 'own-code' } : item('person-add', 'Add ' + code, 'Friend code', { kind: 'add-friend', code });
}

/** A link and the code of an invitation let someone in, so they stay off the
 * screen. With `asked`, that begins before they are whole. The short code of
 * another device is read off its screen, and nobody types that blindly. */
export const isSecret = (query: string, asked = false) => !!readPastedLink(query) || asked && !/^[\w\s-]{0,14}$/u.test(query);
