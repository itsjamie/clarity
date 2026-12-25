import { useEffect, useId, useReducer } from 'react';
import { useNavigate } from 'react-router-dom';
import { Banner } from '@/components/ui/banner';
import { Button, ButtonLink } from '@/components/ui/button';
import { Field, TextInput } from '@/components/ui/field';
import { Skeleton } from '@/components/ui/spinner';
import { lostAccess } from '@/features/groups/session/connection-machine';
import { useGroups, useGroupsSession, useSend } from '@/features/groups/session/groups-context';
import { hasMembership } from '@/features/groups/session/groups-machine';
import { usePhone } from '@/hooks/use-media';
import { usePageTitle } from '@/hooks/use-page-title';
import { useSessionState } from '@/hooks/use-session-state';
import { identityStore } from '@/lib/presence/presence-service';
import { writeAppLink } from '@/lib/rooms/app-link';
import { forgetLinkCode } from '@/lib/storage/session-storage';
import { linkPageTransition, openLinkPage } from '../lib/link-page-machine';
import { OtherBrowser } from './other-browser';
import { StartCard, StepTitle } from './welcome';

/** What the QR code of another device opens, on a phone most of the time. Who
 * comes without a code, from the first start, types it here. */
export function LinkPage({ code: opened }: { code: string | null }) {
  const { status } = useSessionState(identityStore);
  const { account, connection } = useGroups();
  const [page, dispatch] = useReducer(linkPageTransition, opened, openLinkPage);
  const send = useSend();
  const navigate = useNavigate();
  const phone = usePhone();
  const title = useId();
  usePageTitle('Link this browser');

  const attempt = page.kind === 'linking' && page;
  useEffect(() => {
    if (!attempt) return;
    const { code, ticket } = attempt;
    void send({ type: 'redeemDeviceLink', code }).then(outcome => { if (outcome) dispatch({ kind: 'settle', ticket, outcome }); });
  }, [attempt, send]);
  const { kind } = page;
  useEffect(() => {
    // The tab keeps a code only as long as it can be of use.
    if (kind === 'refused' || kind === 'linked') forgetLinkCode('device');
    // On a phone the groups have a page of their own.
    if (kind === 'linked') void navigate(phone ? '/groups' : '/', { replace: true });
  }, [kind, navigate, phone]);

  if (status === 'loading') return <StartCard><div className="first-run__step"><Skeleton rows={4} /></div></StartCard>;
  if (status === 'unsupported') return <StartCard>
    <OtherBrowser title="Open this link in another browser" link={opened ? writeAppLink({ kind: 'device', origin: window.location.origin, code: opened }) : window.location.href} />
  </StartCard>;

  const busy = 'from' in page;
  const leave = <Button size="lg" variant="ghost" disabled={busy} onClick={() => {
    forgetLinkCode('device');
    void navigate('/');
  }}>Not now</Button>;
  // One press would lose an account that only a recovery code brings back.
  const recovered = account.kind === 'recovered' || ('mode' in account && account.mode === 'recovered');
  if (recovered && !lostAccess(connection)) return <StartCard><div className="first-run__step">
    <StepTitle title="This browser uses an account you recovered">
      To use the groups of another device instead, first go back to this device’s own groups. You find that in the settings under Linked devices.
    </StepTitle>
    <ButtonLink to="/settings/devices" size="lg" variant="primary">Open Linked devices</ButtonLink>
    {leave}
  </div></StartCard>;
  if (page.kind === 'refused') return <StartCard><div className="first-run__step">
    {page.why === 'own' ? <StepTitle title="This code is from this device">Open the link on the device that should get your groups.</StepTitle>
      : <StepTitle title="This code no longer works">Each one works once, for 10 minutes. Make a new one on the other device.</StepTitle>}
    <Button size="lg" variant="primary" onClick={() => dispatch({ kind: 'another' })}>Enter another code</Button>
    {leave}
  </div></StartCard>;

  const step = busy ? page.from : page;
  const problem = busy ? undefined : page.problem;
  return <StartCard>
    <form className="first-run__step" aria-labelledby={title} onSubmit={event => {
      event.preventDefault();
      dispatch({ kind: 'link', ticket: Symbol() });
    }}>
      {step.kind === 'asked' ? <>
        <StepTitle id={title} title="Use your groups on this browser?">You get the groups and direct messages of the device that shows this code. Only go on if it is yours.</StepTitle>
        {problem && <Banner tone="error">{problem}</Banner>}
      </> : <>
        <StepTitle id={title} title="Use your groups on this browser">On the device with your groups, open Settings, then Linked devices, and choose “Link a device”.</StepTitle>
        <Field label="Code from the other device" error={problem}>
          {control => <TextInput {...control} autoFocus mono size="lg" maxLength={2048} autoComplete="off" autoCapitalize="characters" autoCorrect="off" spellCheck={false}
            placeholder="K7QM4-RTX9P" readOnly={busy} value={step.text} onChange={event => dispatch({ kind: 'type', text: event.target.value })} />}
        </Field>
      </>}
      <Button type="submit" size="lg" variant="primary" busy={busy} disabled={step.kind === 'typing' && !step.text.trim()}>Link this browser</Button>
      {leave}
      <Afterwards />
    </form>
  </StartCard>;
}

/** What becomes of the groups that are here now. */
function Afterwards() {
  const { account, connection, roster } = useGroups();
  const unsent = Object.keys(useGroupsSession().getDrafts()).length > 0;
  if (account.kind === 'own' && hasMembership(roster)) return <p className="quiet">
    The groups of this browser stay here. You can switch back in Settings.{unsent && ' What you were typing is cleared.'}
  </p>;
  if (account.kind === 'linked' && !lostAccess(connection)) return <p className="quiet">
    This browser already uses the groups of another device. A code from a different one replaces them{unsent ? ' and clears what you were typing.' : '.'}
  </p>;
  return null;
}
