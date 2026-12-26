import { useEffect } from 'react';
import { useCommand, useGroups, useGroupsSession } from '@/features/groups/session/groups-context';

/** Asks for a private list when its section opens, and again after a lost
 * connection. The section forgets it when it closes. */
export function usePrivateList(type: 'listBlocks' | 'listDevices', allowed = true) {
  const session = useGroupsSession();
  const { connection, notice } = useGroups();
  const { busy, failure, retry, run } = useCommand();
  const wanted = allowed && connection.kind === 'online';
  useEffect(() => { if (wanted) void run({ type }); }, [run, type, wanted]);
  useEffect(() => () => session.dismissNotice(), [session]);
  return { notice, busy, failure, retry };
}
