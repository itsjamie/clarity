import type { ChatEntry } from '@/lib/chat/chat-log';

export type RoomTab = 'chat' | 'people' | 'stats';

/**
 * Where the panel goes. `beside` and `below` have room of their own next to the stage. A `drawer`
 * covers part of the stage on a middling window, and a `card` floats over it in theatre and full
 * screen.
 */
export type PanelPlace = 'beside' | 'below' | 'drawer' | 'card';

/**
 * The room's side panel: Chat, People and Stats.
 *
 *   resting    as its place has it: shown where it has room of its own, else out of the way
 *   called     someone opened it
 *   dismissed  someone closed it where it would otherwise show
 *
 *   any    --toggle(tab)-->  called at that tab, or closed when that tab is showing
 *   any    --select(tab)-->  the same kind at that tab
 *   any    --close-->        dismissed where it has room of its own, else resting
 *   called --moved-->        resting (what covered one layout does not cover the next)
 *
 * `read` is the last chat entry that was on screen. Only a chat that shows moves it, and never
 * back. No terminal state: the room owns it and discards it on leaving.
 */
export interface RoomPanelState {
  kind: 'resting' | 'called' | 'dismissed';
  tab: RoomTab;
  read: number;
}

export type RoomPanelEvent =
  | { kind: 'toggle'; tab: RoomTab; place: PanelPlace }
  | { kind: 'select'; tab: RoomTab }
  | { kind: 'close'; place: PanelPlace }
  | { kind: 'moved' }
  | { kind: 'displayed'; through: number; place: PanelPlace };

export const RESTING_PANEL: RoomPanelState = { kind: 'resting', tab: 'chat', read: 0 };

/** The tab on screen, or `null` while the panel is out of the way. */
export function shownTab(panel: RoomPanelState, place: PanelPlace): RoomTab | null {
  const shown = panel.kind === 'resting' ? hasOwnRoom(place) : panel.kind === 'called';
  return shown ? panel.tab : null;
}

export function roomPanelTransition(panel: RoomPanelState, event: RoomPanelEvent): RoomPanelState {
  switch (event.kind) {
    case 'toggle':
      return shownTab(panel, event.place) === event.tab
        ? close(panel, event.place)
        : { ...panel, kind: 'called', tab: event.tab };
    case 'select':
      return { ...panel, tab: event.tab };
    case 'close':
      return close(panel, event.place);
    case 'moved':
      return panel.kind === 'called' ? { ...panel, kind: 'resting' } : panel;
    case 'displayed':
      return shownTab(panel, event.place) === 'chat' && event.through > panel.read
        ? { ...panel, read: event.through }
        : panel;
  }
}

/** How many messages from others came since `read`. */
export function unreadMessages(entries: readonly ChatEntry[], read: number): number {
  return entries.filter((entry) => entry.id > read && entry.kind === 'message' && !entry.self).length;
}

function hasOwnRoom(place: PanelPlace): boolean {
  return place === 'beside' || place === 'below';
}

function close(panel: RoomPanelState, place: PanelPlace): RoomPanelState {
  return { ...panel, kind: hasOwnRoom(place) ? 'dismissed' : 'resting' };
}
