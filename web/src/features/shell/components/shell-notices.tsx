import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { PlayingElsewhere } from '@/features/groups/components/conversation/playing-elsewhere';
import { explain } from '@/features/groups/session/errors';
import { useGroups, useGroupsSession } from '@/features/groups/session/groups-context';
import { useLive } from '@/features/groups/session/live-context';

/** What concerns the whole app, above whatever page is open. */
export function ShellNotices() {
  const session = useGroupsSession();
  const { alert } = useGroups();
  const { unreachable } = useLive();
  return <>
    {alert && <Banner tone="error" action={<Button size="sm" onClick={session.dismissAlert}>OK</Button>}>{alert.kind === 'unsaved'
      ? 'This browser couldn’t save which account you use. You’ll have to choose it again next time.'
      : 'Your last change didn’t go through. ' + explain(alert.command, alert.outcome)}</Banner>}
    {unreachable && <Banner tone="warning">Can’t reach the server. Trying again…</Banner>}
    <PlayingElsewhere />
  </>;
}
