import { WATCH_LIMIT } from '@/features/voice/share-view-machine';

/** A watched publication starts inline (no entry). A press can open a separate
 * window, or leave it inline with a blocked notice. A browser PiP enter event
 * replaces only the previous native PiP. Closing, returning, clearing a notice
 * or retiring a subscription removes only the entry with that exact owner.
 * Pause and track replacement within the publication keep its place. There is
 * no terminal state. The call discards the collection when it ends. */
export type ScreenPlace =
  | { kind: 'native'; host: HTMLVideoElement }
  | { kind: 'popup'; host: Window; slot: number; body: HTMLElement }
  | { kind: 'blocked'; host: object };

export type Floating = Exclude<ScreenPlace, { kind: 'blocked' }>;
export type ScreenWindows = ReadonlyMap<string, ScreenPlace>;
export type WindowEvent =
  | { kind: 'open'; id: string; place: ScreenPlace }
  | { kind: 'back'; id: string; host: object };

export function floating(place: ScreenPlace | undefined): Floating | undefined {
  return place?.kind === 'blocked' ? undefined : place;
}

export function freeCorner(windows: ScreenWindows): number | undefined {
  for (let slot = 0; slot < WATCH_LIMIT; slot++) {
    if (![...windows.values()].some(place => place.kind === 'popup' && place.slot === slot)) return slot;
  }
}

export function screenWindows(state: ScreenWindows, event: WindowEvent): ScreenWindows {
  const current = state.get(event.id);
  if (event.kind === 'back') {
    if (current?.host !== event.host) return state;
    const next = new Map(state);
    next.delete(event.id);
    return next;
  }
  if (floating(current)) return state;
  const next = new Map(state);
  if (event.place.kind === 'native') {
    for (const [id, place] of next) if (place.kind === 'native') next.delete(id);
  }
  return next.set(event.id, event.place);
}
