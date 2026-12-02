/**
 * The app-wide overlay: at most one of the command palette and the
 * create-room dialog is open.
 *
 *   none ──toggle-palette | open-palette──▶ palette
 *   palette ──toggle-palette | close | navigate──▶ none
 *   none | palette ──open-create-room──▶ create-room
 *   create-room ──close | room-created──▶ none
 *
 * The create-room dialog is modal: while it is open the palette shortcuts and
 * navigation shortcuts do nothing, so a submit in flight is never orphaned.
 */
export type ShellOverlay = { kind: 'none' } | { kind: 'palette' } | { kind: 'create-room' };

export type ShellOverlayEvent =
  | { type: 'toggle-palette' }
  | { type: 'open-palette' }
  | { type: 'open-create-room' }
  | { type: 'close' }
  /** The dialog's room was created and the app is moving to it. */
  | { type: 'room-created' }
  /** A navigation shortcut; it may only leave from `none` or the palette. */
  | { type: 'navigate' };

export const NO_OVERLAY: ShellOverlay = { kind: 'none' };
const PALETTE: ShellOverlay = { kind: 'palette' };
const CREATE_ROOM: ShellOverlay = { kind: 'create-room' };

/** The pure transition function; returns `overlay` itself when nothing changes. */
export function overlayTransition(overlay: ShellOverlay, event: ShellOverlayEvent): ShellOverlay {
  switch (event.type) {
    case 'toggle-palette':
      if (overlay.kind === 'create-room') return overlay;
      return overlay.kind === 'palette' ? NO_OVERLAY : PALETTE;
    case 'open-palette':
      return overlay.kind === 'none' ? PALETTE : overlay;
    case 'open-create-room':
      return overlay.kind === 'create-room' ? overlay : CREATE_ROOM;
    case 'close':
    case 'room-created':
      return overlay.kind === 'none' ? overlay : NO_OVERLAY;
    case 'navigate':
      return overlay.kind === 'palette' ? NO_OVERLAY : overlay;
  }
}

/** Whether a navigation shortcut may run with `overlay` open. */
export function allowsNavigation(overlay: ShellOverlay): boolean {
  return overlay.kind !== 'create-room';
}
