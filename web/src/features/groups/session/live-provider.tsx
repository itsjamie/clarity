import { useMemo, type ReactNode } from 'react';
import { useLasting, useLinger } from '@/hooks/use-lasting';
import { useSessionState } from '@/hooks/use-session-state';
import { contactsStore, presenceStore } from '@/lib/presence/presence-service';
import { useGroups } from './groups-context';
import { LiveContext } from './live-context';

/** Follows both connections for every page at once, so that no two parts of the
 * screen disagree. A lost connection is often back immediately. Until a moment
 * has passed, nothing changes. */
export function LiveProvider({ children }: { children: ReactNode }) {
  const { presence, untold } = usePresence();
  const { connection, known, roster } = useGroups();
  const { kind } = connection;
  const stale = useLasting(kind !== 'online');
  const lost = useLasting(kind === 'reconnecting' || (kind === 'connecting' && connection.attempt > 0));
  // The first try may take a little longer. A slow answer is an answer too.
  const slow = useLasting(kind === 'connecting', 5_000);
  const live = useMemo(() => ({ presence, untold, roster: known && !stale ? roster : undefined, unreachable: lost || slow }),
    [known, lost, presence, roster, slow, stale, untold]);
  return <LiveContext.Provider value={live}>{children}</LiveContext.Provider>;
}

function usePresence() {
  const { status, friends, requests, names } = useSessionState(presenceStore);
  const { contacts } = useSessionState(contactsStore);
  // The server says hello first and tells about people one answer later. That
  // answer names nobody only when none of your friends kept you.
  const silent = status === 'ready' && friends.length + requests.length === 0 && contacts.some(contact => contact.confirmed);
  const nobody = useLasting(silent);
  const told = status === 'ready' && (!silent || nobody);
  return {
    presence: useLinger(useMemo(() => told ? { friends, requests, names } : undefined, [friends, names, requests, told])),
    untold: useLasting(status !== 'ready'),
  };
}
