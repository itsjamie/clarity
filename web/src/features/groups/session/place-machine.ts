import type { GroupSnapshot } from '@/generated/protocol';
import { canManage } from './permissions';

export type GroupSection = 'overview' | 'channels' | 'members' | 'invitations' | 'banned';

/** Where the user is in groups. Group stands for a group that has no text
 * channel to open. */
export type Place =
  | { kind: 'none' }
  | { kind: 'add' }
  /** An invitation to look at before joining. */
  | { kind: 'invitation'; code: string }
  | { kind: 'group'; groupId: string }
  | { kind: 'conversation'; groupId: string; channelId: string }
  | { kind: 'direct'; groupId: string }
  | { kind: 'call' }
  | { kind: 'group-settings'; groupId: string; section: GroupSection };

export type Destination = Extract<Place, { kind: 'conversation' | 'direct' }>;

/** What a place is called, for the notice after it is gone. */
export type Label = { kind: 'channel'; name: string; group: string } | { kind: 'group'; name: string } | { kind: 'person'; code: string };

/**
 * The current place, how to get back to earlier ones, and what is worth
 * offering again. All of it stays in memory. A browser history entry holds only
 * the number of a visit, so no private ID and no invitation leaves this tab.
 *
 * Go starts a visit under a new number and forgets the visits that the browser
 * dropped with its forward entries. Visit returns to an earlier one. A number
 * from before a reload is unknown and leads to none. Every place is checked
 * against the last roster: a conversation needs its text channel, a DM or a
 * request its pair, and settings their group and a section this role may see.
 * A place that fails falls back to another channel of its group, and to none
 * when the group itself is gone. None means that nothing is chosen, so the
 * screen picks a default or goes Home. A roster that takes away the place on
 * screen says so once in loss, which names the group when all of it is gone. The
 * user's own change, such as leaving, does not.
 * The end of a call returns from it to the visit before it. Dismiss clears the
 * loss, and so does going somewhere. Clear forgets everything with the account.
 * No terminal state.
 */
export interface Places {
  place: Place;
  visit: number;
  visits: Readonly<Record<number, Place>>;
  /** Conversations, the last one first. */
  recent: readonly Destination[];
  /** The last open text channel of each group. */
  channels: Readonly<Record<string, string>>;
  label?: Label;
  loss?: Label;
}

export type PlaceEvent =
  | { kind: 'go'; place: Place; visit: number; groups: GroupSnapshot[]; code: string }
  | { kind: 'visit'; visit: number; groups: GroupSnapshot[]; code: string }
  | { kind: 'roster'; groups: GroupSnapshot[]; code: string; shown: boolean }
  | { kind: 'callOver'; groupId?: string; groups: GroupSnapshot[]; code: string }
  | { kind: 'dismiss' | 'clear' };

const none = { kind: 'none' } as const;
export const nowhere: Places = { place: none, visit: 0, visits: {}, recent: [], channels: {} };

export function samePlace(a: Place, b: Place): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === 'conversation' && b.kind === 'conversation') return a.groupId === b.groupId && a.channelId === b.channelId;
  if (a.kind === 'group-settings' && b.kind === 'group-settings') return a.groupId === b.groupId && a.section === b.section;
  if (a.kind === 'invitation' && b.kind === 'invitation') return a.code === b.code;
  return groupOf(a) === groupOf(b);
}

export function groupOf(place: Place) {
  return 'groupId' in place ? place.groupId : undefined;
}

/** The sections that have something to do or to read for this member. */
export function sectionsFor(group: GroupSnapshot, code: string): GroupSection[] {
  return canManage(group, code) ? ['overview', 'channels', 'members', 'invitations', 'banned'] : ['overview', 'members'];
}

/** Where opening a group leads: its last open text channel, else its first. */
export function entrance(group: GroupSnapshot, last?: string): Place {
  if (group.direct) return { kind: 'direct', groupId: group.id };
  const texts = group.channels.filter(channel => channel.kind === 'text');
  const channel = texts.find(item => item.id === last) ?? texts[0];
  return channel ? { kind: 'conversation', groupId: group.id, channelId: channel.id } : { kind: 'group', groupId: group.id };
}

/** Whether the way to a first group is all there is to see. */
export function addsFirstGroup(place: Place, groups: GroupSnapshot[]) {
  return place.kind === 'add' && groups.every(group => group.direct);
}

/** Where Groups opens when nothing is chosen: the last conversation, else the
 * first group, else the page that adds one. */
export function arrival(places: Places, groups: GroupSnapshot[]): Place {
  const last = places.recent.find(place => place.kind === 'conversation' && groups.some(group => group.id === place.groupId));
  if (last) return last;
  const group = groups.find(item => !item.direct);
  return group ? entrance(group, places.channels[group.id]) : { kind: 'add' };
}

/** The place itself while the roster still has it, else its replacement. */
function checked(place: Place, groups: GroupSnapshot[], code: string, channels: Places['channels']): Place {
  if (!('groupId' in place)) return place;
  const group = groups.find(item => item.id === place.groupId);
  if (!group || !!group.direct !== (place.kind === 'direct')) return none;
  if (place.kind === 'direct') return place;
  if (place.kind === 'group-settings') {
    return sectionsFor(group, code).includes(place.section) ? place : { ...place, section: 'overview' };
  }
  if (place.kind === 'conversation' && group.channels.some(item => item.id === place.channelId && item.kind === 'text')) return place;
  return entrance(group, channels[group.id]);
}

function labelOf(place: Place, groups: GroupSnapshot[]): Label | undefined {
  const group = groups.find(item => item.id === groupOf(place));
  if (!group) return;
  if (group.direct) return { kind: 'person', code: group.direct.peer };
  const channel = place.kind === 'conversation' && group.channels.find(item => item.id === place.channelId);
  return channel ? { kind: 'channel', name: channel.name, group: group.name } : { kind: 'group', name: group.name };
}

/** Records an arrival. The caller has already checked the place. */
function arrived(places: Places, place: Place, visit: number, groups: GroupSnapshot[]): Places {
  const rest = { ...places };
  delete rest.loss;
  delete rest.label;
  const label = labelOf(place, groups);
  const recent = place.kind === 'conversation' || place.kind === 'direct'
    ? [place, ...places.recent.filter(item => !samePlace(item, place))].slice(0, 5) : places.recent;
  const channels = place.kind === 'conversation' ? { ...places.channels, [place.groupId]: place.channelId } : places.channels;
  return { ...rest, place, visit, visits: { ...places.visits, [visit]: place }, recent, channels, ...(label && { label }) };
}

export function placeTransition(places: Places, event: PlaceEvent): Places {
  switch (event.kind) {
    case 'clear':
      return nowhere;
    case 'dismiss': {
      if (!places.loss) return places;
      const rest = { ...places };
      delete rest.loss;
      return rest;
    }
    case 'go': {
      const { groups, code, visit } = event;
      // The browser drops its forward entries here. Fifty steps back is plenty.
      const visits = Object.fromEntries(Object.entries(places.visits)
        .filter(([number]) => Number(number) <= places.visit).slice(-50));
      return arrived({ ...places, visits }, checked(event.place, groups, code, places.channels), visit, groups);
    }
    case 'visit': {
      const { groups, code, visit } = event;
      const place = checked(places.visits[visit] ?? none, groups, code, places.channels);
      if (visit === places.visit && samePlace(place, places.place)) return places;
      return arrived(places, place, visit, groups);
    }
    case 'roster': {
      const { groups, code, shown } = event;
      const recent = places.recent.filter(place => samePlace(checked(place, groups, code, {}), place));
      const channels = Object.fromEntries(Object.entries(places.channels).filter(([groupId, channelId]) =>
        groups.some(group => group.id === groupId && group.channels.some(channel => channel.id === channelId))));
      const kept = { ...places, recent, channels };
      const place = checked(places.place, groups, code, channels);
      if (samePlace(place, places.place)) return { ...kept, label: labelOf(place, groups) };
      const next = arrived(kept, place, places.visit, groups);
      // A group that gets its first text channel, or a role that hides a
      // section, moves the user without taking anything away.
      const moved = places.place.kind === 'group-settings' && place.kind === 'group-settings';
      const { label } = places;
      if (!shown || !label || moved || places.place.kind === 'group') return next;
      return { ...next, loss: label.kind === 'channel' && place.kind === 'none' ? { kind: 'group', name: label.group } : label };
    }
    case 'callOver': {
      if (places.place.kind !== 'call') return places;
      const { groups, code, groupId } = event;
      const earlier = Object.entries(places.visits).filter(([number]) => Number(number) < places.visit)
        .map(([, place]) => place).reverse();
      for (const place of earlier) {
        const back = checked(place, groups, code, places.channels);
        if (back.kind !== 'call' && back.kind !== 'none' && samePlace(back, place)) return arrived(places, back, places.visit, groups);
      }
      const group = groups.find(item => item.id === groupId);
      return arrived(places, group ? entrance(group, places.channels[group.id]) : none, places.visit, groups);
    }
  }
}
