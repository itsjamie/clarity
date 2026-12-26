/** Heard by the room that is on screen; see `useRoomView`. */
export const THEATRE_TOGGLE_EVENT = 'clarity:theatre-toggle';

/**
 * Toggles theatre in whichever room is on screen, from code that has no handle
 * on it (the command palette). Does nothing outside a room.
 */
export function requestTheatreToggle(): void {
  window.dispatchEvent(new Event(THEATRE_TOGGLE_EVENT));
}
