/**
 * The app-wide overlay: at most one of the search palette, the create-room
 * dialog and the add-friend dialog is open.
 *
 *   none ──toggle-palette | open-palette──▶ palette (search)
 *   none ──open-link──▶ palette (link)
 *   palette ──toggle-palette | close | navigate──▶ none
 *   none | palette ──open-create-room──▶ create-room
 *   none | palette ──open-add-friend──▶ add-friend
 *   create-room ──close | room-created──▶ none
 *   add-friend ──close──▶ none
 *
 * Entry says how the palette opens: ready to search, or ready for a pasted
 * link or code. During a call it stays under the question that some links ask,
 * until their page opens. Add-friend can start with a code that was pasted into
 * the palette. Both dialogs are modal: while one is open the
 * shortcuts for the palette, for the other dialog and for navigation do
 * nothing, so nothing typed or on its way is lost.
 */
export type ShellOverlay =
  | { kind: 'none' }
  | { kind: 'palette'; entry: 'search' | 'link' }
  | { kind: 'create-room' }
  | { kind: 'add-friend'; code?: string };

export type ShellOverlayEvent =
  | { type: 'toggle-palette' }
  | { type: 'open-palette' }
  /** Something asks for a link or a code. */
  | { type: 'open-link' }
  | { type: 'open-create-room' }
  | { type: 'open-add-friend'; code?: string }
  | { type: 'close' }
  /** The dialog's room was created and the app is moving to it. */
  | { type: 'room-created' }
  /** A navigation shortcut, or another page that opened. It may only leave from
   * `none` or the palette. */
  | { type: 'navigate' };

export const NO_OVERLAY: ShellOverlay = { kind: 'none' };
const PALETTE: ShellOverlay = { kind: 'palette', entry: 'search' };
const LINK: ShellOverlay = { kind: 'palette', entry: 'link' };
const CREATE_ROOM: ShellOverlay = { kind: 'create-room' };

/** The pure transition function; returns `overlay` itself when nothing changes. */
export function overlayTransition(overlay: ShellOverlay, event: ShellOverlayEvent): ShellOverlay {
  switch (event.type) {
    case 'toggle-palette':
      if (isDialog(overlay)) return overlay;
      return overlay.kind === 'palette' ? NO_OVERLAY : PALETTE;
    case 'open-palette':
      return overlay.kind === 'none' ? PALETTE : overlay;
    case 'open-link':
      return overlay.kind === 'none' ? LINK : overlay;
    case 'open-create-room':
      return isDialog(overlay) ? overlay : CREATE_ROOM;
    case 'open-add-friend':
      return isDialog(overlay) ? overlay : { kind: 'add-friend', ...(event.code && { code: event.code }) };
    case 'close':
    case 'room-created':
      return overlay.kind === 'none' ? overlay : NO_OVERLAY;
    case 'navigate':
      return overlay.kind === 'palette' ? NO_OVERLAY : overlay;
  }
}

/** Whether a navigation shortcut may run with `overlay` open. */
export function allowsNavigation(overlay: ShellOverlay): boolean {
  return !isDialog(overlay);
}

function isDialog(overlay: ShellOverlay) {
  return overlay.kind === 'create-room' || overlay.kind === 'add-friend';
}
