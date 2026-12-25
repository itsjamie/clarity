import { useCallback, useEffect, useState } from 'react';
import { Outlet, useLocation, useNavigate } from 'react-router-dom';
import { CallProvider } from '@/features/groups/components/call/call-provider';
import { ScreenRecording } from '@/features/groups/components/recording/screen-recording';
import { GroupsProvider } from '@/features/groups/session/groups-provider';
import { LiveProvider } from '@/features/groups/session/live-provider';
import { AddFriendDialog } from '@/features/shell/components/add-friend';
import { CommandPalette } from '@/features/shell/components/command-palette';
import { CreateRoomDialog } from '@/features/shell/components/create-room-dialog';
import { RoomGuard } from '@/features/shell/components/room-guard';
import { allowsNavigation, NO_OVERLAY, overlayTransition, type ShellOverlay, type ShellOverlayEvent } from '@/features/shell/lib/overlay-machine';
import { useGlobalHotkeys } from '@/hooks/use-global-hotkeys';
import { useSessionState } from '@/hooks/use-session-state';
import { useStrayFiles } from '@/hooks/use-stray-files';
import { useVisibleViewport } from '@/hooks/use-visible-viewport';
import { identityStore } from '@/lib/presence/presence-service';

export interface RootOutletContext {
  openCreateRoom: () => void;
  openAddFriend: () => void;
  /** Opens the search, ready for words or for a pasted link or code. */
  openPalette: () => void;
  openLink: () => void;
  /** Whether the last page before a room was groups. */
  fromGroups: boolean;
}

/** Above every route: the one groups session, so no page can end a call or a
 * recording or lose a draft, and the overlays that work anywhere. */
export function RootRoute() {
  useVisibleViewport();
  useStrayFiles();
  return (
    <GroupsProvider>
      <LiveProvider>
        <CallProvider>
          <ScreenRecording />
          <RoomGuard><Overlays /></RoomGuard>
        </CallProvider>
      </LiveProvider>
    </GroupsProvider>
  );
}

/** At most one overlay is open. `overlayTransition` decides. */
function Overlays() {
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const { publicKeyBase64 } = useSessionState(identityStore);

  const [fromGroups, setFromGroups] = useState(false);
  const inRoom = pathname.startsWith('/present/') || pathname.startsWith('/r/');
  useEffect(() => { if (!inRoom) setFromGroups(pathname === '/groups'); }, [inRoom, pathname]);

  const [overlay, setOverlay] = useState<ShellOverlay>(NO_OVERLAY);
  const dispatch = useCallback((event: ShellOverlayEvent) => setOverlay(current => overlayTransition(current, event)), []);
  // During a call the search waits under the question about it. Another page
  // opened, so it is done.
  useEffect(() => dispatch({ type: 'navigate' }), [dispatch, pathname]);
  const openCreateRoom = useCallback(() => dispatch({ type: 'open-create-room' }), [dispatch]);
  const openPalette = useCallback(() => dispatch({ type: 'open-palette' }), [dispatch]);
  const openLink = useCallback(() => dispatch({ type: 'open-link' }), [dispatch]);
  const close = useCallback(() => dispatch({ type: 'close' }), [dispatch]);
  const navigateTo = (path: string) => {
    if (!allowsNavigation(overlay)) return;
    dispatch({ type: 'navigate' });
    void navigate(path);
  };
  // Friends need an identity, and the way to their page gives you one.
  const addFriend = (code?: string) => {
    if (publicKeyBase64) dispatch({ type: 'open-add-friend', code });
    else if (!inRoom) navigateTo('/friends');
  };
  const openAddFriend = () => addFriend();
  useGlobalHotkeys({
    onTogglePalette: () => dispatch({ type: 'toggle-palette' }),
    onCreateRoom: openCreateRoom,
    onAddFriend: openAddFriend,
    onOpenSettings: () => navigateTo('/settings'),
  });

  return (
    <>
      <Outlet context={{ openCreateRoom, openAddFriend, openPalette, openLink, fromGroups } satisfies RootOutletContext} />
      {overlay.kind === 'create-room' && <CreateRoomDialog onClose={close} onCreated={() => dispatch({ type: 'room-created' })} />}
      {overlay.kind === 'add-friend' && <AddFriendDialog code={overlay.code} onClose={close} />}
      {overlay.kind === 'palette' && <CommandPalette entry={overlay.entry} onClose={close} onCreateRoom={openCreateRoom} onAddFriend={addFriend} />}
    </>
  );
}
