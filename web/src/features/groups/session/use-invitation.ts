import { useEffect, useState, useSyncExternalStore } from 'react';
import { usePhone } from '@/hooks/use-media';
import { InvitationControl } from './invitation-control';
import { useGroups, useGroupsSession } from './groups-context';
import { entrance } from './place-machine';

/** One invitation: where it leads, and what someone can do with it. Another
 * code needs another key. */
export function useInvitation(code: string) {
  const session = useGroupsSession();
  const [control] = useState(() => new InvitationControl(session, code));
  const invitation = useSyncExternalStore(control.subscribe, control.getSnapshot);
  useEffect(() => control.look(), [control]);
  const offline = invitation.kind === 'unreached' && invitation.why === 'offline';
  useEffect(() => {
    if (!offline) return;
    window.addEventListener('online', control.look);
    return () => window.removeEventListener('online', control.look);
  }, [control, offline]);
  return { invitation, look: control.look, join: control.join, edited: control.edited };
}

/** Opens a group that this account is in, in place of the page that led there. */
export function useOpenGroup() {
  const session = useGroupsSession();
  const { go } = useGroups();
  const phone = usePhone();
  return (groupId?: string) => {
    const { roster, places } = session.getSnapshot();
    const group = roster.find(item => item.id === groupId);
    go(group && entrance(group, places.channels[group.id]), { replace: true, list: phone && 'under' });
  };
}
