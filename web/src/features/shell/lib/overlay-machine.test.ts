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

const palette: ShellOverlay = { kind: 'palette' };
const createRoom: ShellOverlay = { kind: 'create-room' };

describe('shell overlay machine', () => {
  it('toggles the palette open and closed', () => {
    expect(run(NO_OVERLAY, { type: 'toggle-palette' })).toEqual(palette);
    expect(run(NO_OVERLAY, { type: 'toggle-palette' }, { type: 'toggle-palette' })).toEqual(NO_OVERLAY);
    expect(run(NO_OVERLAY, { type: 'open-palette' })).toEqual(palette);
  });

  it('replaces the palette with the create-room dialog', () => {
    expect(overlayTransition(palette, { type: 'open-create-room' })).toEqual(createRoom);
    expect(overlayTransition(NO_OVERLAY, { type: 'open-create-room' })).toEqual(createRoom);
  });

  it('never opens the palette over the create-room dialog', () => {
    expect(overlayTransition(createRoom, { type: 'toggle-palette' })).toBe(createRoom);
    expect(overlayTransition(createRoom, { type: 'open-palette' })).toBe(createRoom);
  });

  it('closes the dialog once its room is created', () => {
    expect(overlayTransition(createRoom, { type: 'room-created' })).toEqual(NO_OVERLAY);
    expect(overlayTransition(createRoom, { type: 'close' })).toEqual(NO_OVERLAY);
  });

  it('lets navigation shortcuts close the palette but not the modal dialog', () => {
    expect(overlayTransition(palette, { type: 'navigate' })).toEqual(NO_OVERLAY);
    expect(overlayTransition(createRoom, { type: 'navigate' })).toBe(createRoom);
    expect(allowsNavigation(palette)).toBe(true);
    expect(allowsNavigation(NO_OVERLAY)).toBe(true);
    expect(allowsNavigation(createRoom)).toBe(false);
  });
});
