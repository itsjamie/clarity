import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { Skeleton } from '@/components/ui/spinner';
import { lacksGroups } from '../session/connection-machine';
import { explainFailure } from '../session/errors';
import { useGroups } from '../session/groups-context';

/** Stands in for something that needs the groups of this account while they
 * are not known, and says why. Nothing once they are. */
export function GroupsNeeded({ rows = 3 }: { rows?: number }) {
  const { account, connection, known, retry } = useGroups();
  if (known) return null;
  if (account.kind === 'invalid') return <Banner tone="error">This browser no longer knows which device’s groups it uses. Use its own groups in the settings under Linked devices, then link it again.</Banner>;
  // A server without groups is no mistake, and the app asks again by itself.
  if (lacksGroups(connection)) return <Banner tone="info">{explainFailure('disabled')}</Banner>;
  if (connection.kind === 'failed') return <Banner tone="error" action={<Button size="sm" onClick={retry}>Try again</Button>}>{explainFailure(connection.error)}</Banner>;
  return <Skeleton rows={rows} label="Connecting to your groups" />;
}
