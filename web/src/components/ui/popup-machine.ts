export interface Point {
  x: number;
  y: number;
}

/** What takes focus as a popup opens: the panel itself, or its first or last item. */
export type PopupEntry = 'panel' | 'first' | 'last';

/**
 * A menu or popover beside the control that opens it.
 *
 * - `closed`: nothing is rendered.
 * - `open`: the panel hangs from `anchor`. A context menu also has the point inside the anchor
 *   where it was asked for; otherwise `point` is null. `entry` takes focus first, and `origin`
 *   gets focus back when the panel closes.
 *
 * `toggle` opens beside the trigger, or beside what it stands for, and closes an open panel.
 * `summon` opens at a point, and moves a panel that is already open. `close` always ends in
 * `closed`. There is no terminal state, and no timer that could act on a later opening.
 */
export type Popup = { kind: 'closed' } | OpenPopup;

export interface OpenPopup {
  kind: 'open';
  anchor: HTMLElement;
  point: Point | null;
  entry: PopupEntry;
  origin: HTMLElement | null;
}

export type PopupEvent =
  | { kind: 'toggle'; trigger: HTMLElement; anchor?: HTMLElement; entry: PopupEntry }
  | { kind: 'summon'; over: HTMLElement; point: Point; entry: PopupEntry; origin: HTMLElement | null }
  | { kind: 'close' };

export const CLOSED: Popup = { kind: 'closed' };

export function popupTransition(popup: Popup, event: PopupEvent): Popup {
  switch (event.kind) {
    case 'toggle': {
      if (popup.kind === 'open') return CLOSED;
      const { trigger, anchor = trigger, entry } = event;
      return { kind: 'open', anchor, point: null, entry, origin: trigger };
    }
    case 'summon': {
      const { over, point, entry, origin } = event;
      return { kind: 'open', anchor: over, point, entry, origin };
    }
    case 'close':
      return CLOSED;
  }
}
