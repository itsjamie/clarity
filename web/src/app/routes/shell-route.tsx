import { useEffect } from 'react';
import { Navigate, Outlet, useLocation, useOutletContext } from 'react-router-dom';
import { useGroupsSession } from '@/features/groups/session/groups-context';
import { ShellFrame } from '@/features/shell/components/shell-frame';
import { useSessionState } from '@/hooks/use-session-state';
import { isIntroduced } from '@/lib/identity/identity-machine';
import { ensurePresenceStarted, identityStore } from '@/lib/presence/presence-service';
import { leftRooms } from '@/lib/rooms/left-rooms';
import type { RootOutletContext } from './root-route';

/** Home, Friends, Groups and Settings, for those who went through the first
 * run. Being here connects this device, and leaving for a room ends the call.
 * A browser that can't keep an identity still has the settings that rooms use. */
export function ShellRoute() {
  const identity = useSessionState(identityStore);
  const left = useSessionState(leftRooms);
  const session = useGroupsSession();
  const root = useOutletContext<RootOutletContext>();
  const settings = useLocation().pathname.startsWith('/settings');
  useEffect(() => { ensurePresenceStarted(); }, []);
  useEffect(() => session.enter(), [session]);
  if (identity.status !== 'loading' && !isIntroduced(identity) && !(identity.status === 'unsupported' && settings)) {
    // The page for guests leads back into a room of theirs.
    return <Navigate to={left.length > 0 ? '/welcome' : '/onboarding'} replace />;
  }
  return <ShellFrame onSearch={root.openPalette} onAddFriend={root.openAddFriend}><Outlet context={root} /></ShellFrame>;
}
