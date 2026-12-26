import { PaneHeader } from '@/components/ui/pane-header';
import { useBack } from '@/hooks/use-back';
import { usePhone } from '@/hooks/use-media';
import { usePageTitle } from '@/hooks/use-page-title';
import { usePaneFocus } from '@/hooks/use-pane-focus';
import { useGroups } from '../../session/groups-context';
import { Invitation } from '../invitation';

/** An invitation that was pasted into the app. Nothing happens before someone
 * saw where it leads. */
export function ReviewInvitation({ code }: { code: string }) {
  const { go } = useGroups();
  const phone = usePhone();
  const heading = usePaneFocus();
  const leave = useBack(() => go({ kind: 'add' }, { replace: true }));
  usePageTitle('Invitation');
  return (
    <section className="page" aria-label="Invitation">
      <PaneHeader title="Invitation" icon="link" titleRef={heading} onBack={phone ? leave : undefined} />
      <div className="request"><Invitation code={code} look="card" onLeave={leave} /></div>
    </section>
  );
}
