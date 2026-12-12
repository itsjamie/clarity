import { useCallback, useState } from 'react';
import { Outlet, useNavigate } from 'react-router-dom';

import { CommandPalette } from '@/features/shell/components/command-palette';
import { CreateRoomDialog } from '@/features/shell/components/create-room-dialog';
import {
  allowsNavigation,
  NO_OVERLAY,
  overlayTransition,
  type ShellOverlay,
  type ShellOverlayEvent,
} from '@/features/shell/lib/overlay-machine';
import { useGlobalHotkeys } from '@/hooks/use-global-hotkeys';
import '@/styles/shell.css';

/**
 * Pathless layout above every route. It owns the overlays that must work
 * anywhere in the app: the create-room dialog (sidebar button, palette, or
 * Ctrl/Cmd+N) and the Ctrl/Cmd+K command palette. At most one is open; see
 * `overlayTransition`.
 */
export function RootRoute() {
  const navigate = useNavigate();
  const [overlay, setOverlay] = useState<ShellOverlay>(NO_OVERLAY);

  const dispatch = useCallback(
    (event: ShellOverlayEvent) => setOverlay((current) => overlayTransition(current, event)),
    [],
  );
  const openCreateRoom = useCallback(() => dispatch({ type: 'open-create-room' }), [dispatch]);
  const openPalette = useCallback(() => dispatch({ type: 'open-palette' }), [dispatch]);
  const closeOverlay = useCallback(() => dispatch({ type: 'close' }), [dispatch]);
  const roomCreated = useCallback(() => dispatch({ type: 'room-created' }), [dispatch]);
  const navigateTo = (path: string) => {
    if (!allowsNavigation(overlay)) return;
    dispatch({ type: 'navigate' });
    void navigate(path);
  };

  useGlobalHotkeys({
    onTogglePalette: () => dispatch({ type: 'toggle-palette' }),
    onCreateRoom: openCreateRoom,
    onAddFriend: () => navigateTo('/friends'),
    onOpenSettings: () => navigateTo('/settings'),
  });

  return (
    <>
      <Outlet context={{ openCreateRoom, openPalette } satisfies RootOutletContext} />
      {overlay.kind === 'create-room' ? (
        <CreateRoomDialog onClose={closeOverlay} onCreated={roomCreated} />
      ) : null}
      {overlay.kind === 'palette' ? (
        <CommandPalette onClose={closeOverlay} onCreateRoom={openCreateRoom} />
      ) : null}
    </>
  );
}

export interface RootOutletContext {
  openCreateRoom: () => void;
  openPalette: () => void;
}
