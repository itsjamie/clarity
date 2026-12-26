import { useNavigate } from 'react-router-dom';
import { Button } from '@/components/ui/button';
import { CopyButton } from '@/components/ui/copy-button';
import { Invitation } from '@/features/groups/components/invitation';
import { touchFirst } from '@/hooks/use-media';
import { usePageTitle } from '@/hooks/use-page-title';
import { useSessionState } from '@/hooks/use-session-state';
import { identityStore } from '@/lib/presence/presence-service';
import { writeAppLink } from '@/lib/rooms/app-link';
import { forgetLinkCode } from '@/lib/storage/session-storage';
import { OtherBrowser } from './other-browser';
import { StartCard, StepTitle } from './welcome';

/** What the link of an invitation opens. A new friend needs no more than a
 * name to get from here into the group. */
export function JoinPage({ code }: { code: string | null }) {
  const { status } = useSessionState(identityStore);
  const navigate = useNavigate();
  usePageTitle('Invitation');
  const link = code && writeAppLink({ kind: 'group', origin: window.location.origin, code });
  const home = () => {
    forgetLinkCode('group');
    void navigate('/');
  };
  return <StartCard>
    {!link ? (
      <div className="first-run__step">
        <StepTitle title="This link is incomplete">Open the whole link you were sent, or ask for a new one.</StepTitle>
        <Button size="lg" onClick={home}>Go to Home</Button>
      </div>
    ) : status === 'unsupported' ? <OtherBrowser title="Open this invitation in another browser" link={link} />
      : <Invitation code={code} look="page" onLeave={home}>{!touchFirst() && <DesktopApp link={link} />}</Invitation>}
  </StartCard>;
}

/** Nothing tells whether the desktop app is there or takes the link, so it can
 * be copied too. */
function DesktopApp({ link }: { link: string }) {
  return <p className="quiet first-run__desktop">
    <span>Using the desktop app? <a href={'clarity-share:' + link}>Open it there.</a></span>
    <CopyButton secret size="sm" variant="ghost" label="Copy link" value={link} />
  </p>;
}
