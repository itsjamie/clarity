import {
  allowsNavigation,
  NO_OVERLAY,
  overlayTransition,
  type ShellOverlay,
  type ShellOverlayEvent,
} from './overlay-machine';

function run(overlay: ShellOverlay, ...events: ShellOverlayEvent[]): ShellOverlay {
  return events.reduce(overlayTransition, overlay);
}

const palette: ShellOverlay = { kind: 'palette', entry: 'search' };
const createRoom: ShellOverlay = { kind: 'create-room' };
const addFriend: ShellOverlay = { kind: 'add-friend' };

describe('shell overlay machine', () => {
  it('toggles the palette open and closed', () => {
    expect(run(NO_OVERLAY, { type: 'toggle-palette' })).toEqual(palette);
    expect(run(NO_OVERLAY, { type: 'toggle-palette' }, { type: 'toggle-palette' })).toEqual(NO_OVERLAY);
    expect(run(NO_OVERLAY, { type: 'open-palette' })).toEqual(palette);
  });

  it('opens ready for a pasted link, and only when nothing else is open', () => {
    const link = overlayTransition(NO_OVERLAY, { type: 'open-link' });
    expect(link).toEqual({ kind: 'palette', entry: 'link' });
    expect(overlayTransition(link, { type: 'toggle-palette' })).toEqual(NO_OVERLAY);
    for (const open of [palette, createRoom]) expect(overlayTransition(open, { type: 'open-link' })).toBe(open);
  });

  it('replaces the palette with the create-room dialog', () => {
    expect(overlayTransition(palette, { type: 'open-create-room' })).toEqual(createRoom);
    expect(overlayTransition(NO_OVERLAY, { type: 'open-create-room' })).toEqual(createRoom);
  });

  it('opens the add-friend dialog, also with a code from the palette', () => {
    expect(overlayTransition(NO_OVERLAY, { type: 'open-add-friend' })).toEqual(addFriend);
    expect(overlayTransition(palette, { type: 'open-add-friend', code: 'clr-MARA-MARA' })).toEqual({ kind: 'add-friend', code: 'clr-MARA-MARA' });
    expect(overlayTransition(addFriend, { type: 'close' })).toEqual(NO_OVERLAY);
  });

  it('never opens anything over a dialog', () => {
    for (const dialog of [createRoom, addFriend]) {
      for (const type of ['toggle-palette', 'open-palette', 'open-link', 'open-create-room', 'open-add-friend'] as const) {
        expect(overlayTransition(dialog, { type }), type).toBe(dialog);
      }
    }
  });

  it('closes the dialog once its room is created', () => {
    expect(overlayTransition(createRoom, { type: 'room-created' })).toEqual(NO_OVERLAY);
    expect(overlayTransition(createRoom, { type: 'close' })).toEqual(NO_OVERLAY);
  });

  it('lets navigation shortcuts close the palette but not a dialog', () => {
    expect(overlayTransition(palette, { type: 'navigate' })).toEqual(NO_OVERLAY);
    expect(allowsNavigation(palette)).toBe(true);
    expect(allowsNavigation(NO_OVERLAY)).toBe(true);
    for (const dialog of [createRoom, addFriend]) {
      expect(overlayTransition(dialog, { type: 'navigate' })).toBe(dialog);
      expect(allowsNavigation(dialog)).toBe(false);
    }
  });
});
