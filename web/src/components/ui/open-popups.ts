/** Presses that already closed a menu or popover. A dialog around it must not close as well. */
export const closingPresses = new WeakSet<Event>();

/** Where focus goes back to from each open menu or popover. A dialog opened from inside one needs
 * it, because the control it was opened with is gone by the time the dialog closes. */
export const popupOrigins = new WeakMap<Element, HTMLElement | null>();
