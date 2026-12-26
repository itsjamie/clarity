import { useEffect, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { ButtonLink } from '@/components/ui/button';
import { OneField } from '@/features/groups/components/one-field';
import { CreateRoomForm } from '@/features/room-creation/components/create-room-form';
import { sharingProblem } from '@/features/room-creation/sharing-problem';
import { useKeptFocus } from '@/hooks/use-kept-focus';
import { useSessionState } from '@/hooks/use-session-state';
import { isIntroduced } from '@/lib/identity/identity-machine';
import { identityStore } from '@/lib/presence/presence-service';
import { useOpenRoom } from '@/lib/rooms/open-room';
import { readPastedLink, type PastedLink } from '@/lib/rooms/pasted-link';
import { keepLinkCode } from '@/lib/storage/session-storage';
import { LeftRooms } from './left-rooms';
import { Welcome } from './welcome';

/** For guests: a room right here, or the link that somebody sent. Everything
 * else needs a name, and this says how to get there. */
export function LandingPage() {
  useEffect(() => { void identityStore.load(); }, []);
  useKeptFocus();
  const create = (
    <section key="create" className="card" aria-labelledby="create-room">
      <h2 id="create-room">Create a room</h2>
      <CreateRoomForm>{({ fields, create: button }) => <>
        {button && <p className="quiet">Send its link to whoever should see your screen. Nobody needs an account.</p>}
        {fields}
        {button}
      </>}</CreateRoomForm>
    </section>
  );
  const others = (
    <div key="others" className="landing__others">
      <JoinCard />
      <SetUpCard />
    </div>
  );
  return (
    <main className="landing">
      <div className="landing__page">
        <Welcome />
        <LeftRooms />
        {/* What works here comes first. */}
        {sharingProblem() ? [others, create] : [create, others]}
        <p className="quiet">Your screen goes straight to each viewer. Where a network blocks that, it takes a backup route, still encrypted.
          A room closes by itself, and its chat disappears with it.</p>
      </div>
    </main>
  );
}

function JoinCard() {
  const openRoom = useOpenRoom();
  const navigate = useNavigate();
  const [text, setText] = useState('');
  const [refused, setRefused] = useState(false);
  const link = readPastedLink(text);
  return (
    <section className="card" aria-labelledby="join">
      <h2 id="join">Join with a link</h2>
      <OneField label="Link to a room or a group" action="Join" mono maxLength={2048} placeholder="Paste it here"
        value={text} hint={leadsElsewhere(link)} error={refused && (link ? 'This link doesn’t work here. Some of it may be missing, so copy the whole link.'
          : 'That isn’t a link. Copy the whole link you were sent, and paste it here.')}
        onChange={value => {
          setText(value);
          setRefused(false);
        }} onSubmit={() => {
          if (!link || link.kind === 'broken') return setRefused(true);
          // Nothing on this page would be lost.
          if (link.kind === 'room' || link.host) return openRoom(link.url);
          keepLinkCode(link);
          void navigate(link.kind === 'group' ? '/join' : '/link');
        }} />
    </section>
  );
}

/** A link may lead to somebody else's server, and that should surprise nobody. */
function leadsElsewhere(link?: PastedLink) {
  return link && link.kind !== 'broken' && link.host && `This ${link.kind === 'room' ? 'room' : 'link'} is on ${link.host}.`;
}

function SetUpCard() {
  const identity = useSessionState(identityStore);
  const { status, displayName } = identity;
  // This browser can have no name, but rooms have settings.
  if (status === 'unsupported') return <ButtonLink to="/settings" variant="ghost" icon="settings">Settings</ButtonLink>;
  const known = isIntroduced(identity);
  return (
    <section className="card" aria-labelledby="set-up">
      <h2 id="set-up">{known ? displayName ? <>Welcome back, <bdi>{displayName}</bdi></> : 'Welcome back' : 'Groups, messages and friends'}</h2>
      <p className="quiet">{known ? 'Your groups, messages and friends are where you left them.'
        : 'Pick a name to chat in groups, call each other and see who is online. No email, no password.'}</p>
      <ButtonLink to={known ? '/' : '/onboarding'} size="lg">{known ? 'Open Clarity Share' : 'Set up Clarity Share'}</ButtonLink>
    </section>
  );
}
