import { useId, useState, type ReactNode } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { Field, TextInput } from '@/components/ui/field';
import { Skeleton } from '@/components/ui/spinner';
import { Switch } from '@/components/ui/switch';
import { useSessionState } from '@/hooks/use-session-state';
import { useStepFocus } from '@/hooks/use-step-focus';
import { isIntroduced } from '@/lib/identity/identity-machine';
import { MAX_PROFILE_NAME_CHARS } from '@/lib/identity/profile-name';
import { identityStore } from '@/lib/presence/presence-service';
import type { Offer } from '../api/preview-invitation';
import { useGroups } from '../session/groups-context';
import { useInvitation, useOpenGroup } from '../session/use-invitation';
import { showMeHint, showMeLabel } from '../visibility';

interface InvitationProps {
  code: string;
  /** `page` is the one step of a page of its own. `card` stands in the app. */
  look: 'page' | 'card';
  /** Goes on without the group. */
  onLeave: () => void;
  /** Below the button, once there is something to join. */
  children?: ReactNode;
}

/** An invitation that someone opened: who sent it, the group it is for, and the
 * way in. Wherever it stands, it says the same and works the same. */
export function Invitation({ code, look, onLeave, children }: InvitationProps) {
  const { invitation, look: again, join, edited } = useInvitation(code);
  const { roster } = useGroups();
  const identity = useSessionState(identityStore);
  const openGroup = useOpenGroup();
  const title = useId();
  const [seen, see] = useState(true);
  const [name, setName] = useState('');
  // Joining makes the profile first. The field stays through that, so whoever
  // has to try again can still change the name.
  const [asks, ask] = useState<boolean>();
  if (asks === undefined && identity.status !== 'loading') ask(!isIntroduced(identity));
  const unnamed = asks && !name.trim();
  const part = { look, onLeave };
  if (invitation.kind === 'looking' || asks === undefined) return <Frame look={look}><Skeleton rows={4} label="Opening the invitation" /></Frame>;
  switch (invitation.kind) {
    case 'unreached':
      return <Result {...part} title={invitation.why === 'offline' ? 'Can’t reach the server' : 'The server is busy'} main={<Button size="lg" variant="primary" onClick={again}>Try again</Button>}>
        {invitation.why === 'offline' ? 'Check your connection, then try again.' : 'Wait a moment, then try again.'}
      </Result>;
    case 'gone':
      return <Result {...part} title="This invitation no longer works">Each one is for one person and a limited time. Ask for a new one.</Result>;
    case 'refused':
      return <Result {...part} offer={invitation.offer} title={<>You can’t join {nameOf(invitation.offer.group)}</>}>
        Ask whoever runs the group if you think this is a mistake.
      </Result>;
    case 'member': {
      const group = roster.find(({ id }) => id === invitation.groupId);
      return <Result {...part} offer={{ group: group?.name }} title={<>You’re already in {nameOf(group?.name ?? invitation.offer?.group)}</>}
        main={<Button size="lg" variant="primary" onClick={() => openGroup(invitation.groupId)}>{group ? 'Open group' : 'Open groups'}</Button>} />;
    }
  }
  const { offer } = invitation;
  const joining = invitation.kind !== 'offered';
  return (
    <form className={frames[look]} aria-labelledby={title} onSubmit={event => {
      event.preventDefault();
      if (unnamed) return;
      void join(seen, name.trim() || undefined).then(entry => { if (entry) openGroup(entry.groupId); });
    }}>
      <Who look={look} id={title} offer={offer} title={offer.group && offer.from ? <><bdi>{offer.from}</bdi> invited you to <bdi>{offer.group}</bdi></> : <>You’re invited to {nameOf(offer.group, 'a group')}</>}>
        {offer.members !== undefined && (offer.members === 1 ? '1 member' : offer.members + ' members')}
      </Who>
      {asks && <Field label="Your name" hint="Friends and people in your groups and rooms see this name.">
        {control => <TextInput {...control} autoFocus size="lg" maxLength={MAX_PROFILE_NAME_CHARS} autoComplete="nickname" value={name} onChange={event => {
          setName(event.target.value);
          edited();
        }} />}
      </Field>}
      <Switch label={showMeLabel} description={showMeHint} checked={seen} onChange={see} />
      {!joining && invitation.problem && <Banner tone="error">{invitation.problem}</Banner>}
      <Actions look={look} busy={joining} onLeave={asks ? undefined : onLeave}
        main={<Button type="submit" size="lg" variant="primary" busy={joining} disabled={unnamed}>Join group</Button>} />
      {children}
    </form>
  );
}

const frames = { page: 'first-run__step', card: 'card request__card' };
const nameOf = (group?: string, unknown = 'this group') => group ? <bdi>{group}</bdi> : unknown;

function Frame({ look, children }: { look: InvitationProps['look']; children: ReactNode }) {
  return <div className={frames[look]}>{children}</div>;
}

interface WhoProps { look: InvitationProps['look']; id?: string; offer?: Offer; title: ReactNode; children?: ReactNode }

function Who({ look, id, offer, title, children }: WhoProps) {
  const heading = useStepFocus();
  return <>
    {look === 'card' && offer?.group && <Avatar name={offer.group} size={72} />}
    <div className={look === 'card' ? 'request__who' : 'first-run__who'}>
      <h2 ref={heading} id={id} tabIndex={-1}>{title}</h2>
      {children && <p>{children}</p>}
    </div>
  </>;
}

/** Beside each other in the app, where the way back comes first. On a page of
 * their own they are as wide as it is. While it joins, leaving would not stop
 * that. */
function Actions({ look, main, busy, onLeave }: { look: InvitationProps['look']; main?: ReactNode; busy?: boolean; onLeave?: () => void }) {
  if (look === 'card') return <div className="request__actions">{onLeave && <Button size="lg" disabled={busy} onClick={onLeave}>{main ? 'Not now' : 'Back'}</Button>}{main}</div>;
  return <>{main}{onLeave && <Button size="lg" variant={main ? 'ghost' : 'neutral'} disabled={busy} onClick={onLeave}>{main ? 'Not now' : 'Go to Home'}</Button>}</>;
}

/** Stands where there is nothing to join. */
function Result({ look, onLeave, main, children, ...who }: Omit<WhoProps, 'id'> & { onLeave: () => void; main?: ReactNode }) {
  return <Frame look={look}>
    <Who look={look} {...who}>{children}</Who>
    <Actions look={look} main={main} onLeave={onLeave} />
  </Frame>;
}
