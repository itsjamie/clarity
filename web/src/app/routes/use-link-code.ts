import { useEffect, useState } from 'react';
import { useGroupsSession } from '@/features/groups/session/groups-context';
import { identityStore } from '@/lib/presence/presence-service';
import type { AppLink } from '@/lib/rooms/app-link';
import { takeLinkCode } from '@/lib/storage/session-storage';

/** For a page that a link opens, outside the shell: its code, and the groups of
 * whoever has a profile here. Another link in the same tab loads no new page,
 * but it is a new visit. */
export function useLinkCode(kind: AppLink['kind']) {
  const session = useGroupsSession();
  const [opened, open] = useState(() => ({ visit: 0, code: takeLinkCode(kind) }));
  useEffect(() => { void identityStore.load(); }, []);
  useEffect(() => session.enter(), [session]);
  useEffect(() => {
    const reopened = () => {
      if (!window.location.hash) return;
      const code = takeLinkCode(kind);
      open(({ visit }) => ({ visit: visit + 1, code }));
    };
    window.addEventListener('hashchange', reopened);
    return () => window.removeEventListener('hashchange', reopened);
  }, [kind]);
  return opened;
}
