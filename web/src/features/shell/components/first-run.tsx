import { useEffect, useId, useReducer, useState } from 'react';
import { Link } from 'react-router-dom';
import { Banner } from '@/components/ui/banner';
import { Button, ButtonLink } from '@/components/ui/button';
import { Field, TextInput } from '@/components/ui/field';
import { noProfile } from '@/features/groups/session/errors';
import { usePhone } from '@/hooks/use-media';
import { usePageTitle } from '@/hooks/use-page-title';
import { useSessionState } from '@/hooks/use-session-state';
import { useStepFocus } from '@/hooks/use-step-focus';
import { isIntroduced } from '@/lib/identity/identity-machine';
import { MAX_PROFILE_NAME_CHARS } from '@/lib/identity/profile-name';
import { identityStore } from '@/lib/presence/presence-service';
import { onboardingTransition } from '../lib/onboarding-machine';
import { FriendCode } from './friend-code';
import { StartCard } from './welcome';

/** A name, then the code that friends need. Nothing else is asked. */
export function FirstRun({ onDone }: { onDone: () => void }) {
  const identity = useSessionState(identityStore);
  const { status } = identity;
  const introduced = isIntroduced(identity);
  const [state, dispatch] = useReducer(onboardingTransition, { kind: 'naming' });
  const [name, setName] = useState('');
  const title = useId();
  usePageTitle('Welcome');
  useEffect(() => { void identityStore.load(); }, []);
  // Whoever was here before needs no introduction.
  useEffect(() => { if (introduced && state.kind === 'naming') onDone(); }, [introduced, onDone, state.kind]);

  const submit = async () => {
    if (state.kind !== 'naming' || !name.trim()) return;
    dispatch({ kind: 'submit' });
    try {
      // Linking this browser went wrong, and left a profile without a name.
      if (status === 'ready') identityStore.setDisplayName(name.trim());
      else await identityStore.create(name.trim());
      dispatch({ kind: 'created' });
    } catch {
      dispatch({ kind: 'failed', failure: noProfile });
    }
  };

  return (
    <StartCard>
      {state.kind === 'done' ? <YourCode onDone={onDone} /> : status === 'unsupported' ? <GuestsOnly />
        : <form className="first-run__step" aria-labelledby={title} onSubmit={event => {
          event.preventDefault();
          void submit();
        }}>
          <h2 id={title}>What should we call you?</h2>
          <Field label="Your name" hint="Friends and people in your groups and rooms see this name." error={state.kind === 'naming' && state.failure}>
            {control => <TextInput {...control} autoFocus size="lg" maxLength={MAX_PROFILE_NAME_CHARS} autoComplete="nickname" value={name}
              onChange={event => setName(event.target.value)} />}
          </Field>
          <Button type="submit" size="lg" variant="primary" busy={state.kind === 'creating'} disabled={!name.trim()}>Continue</Button>
          <ButtonLink to="/welcome" size="lg" variant="ghost">Continue as guest</ButtonLink>
          <p className="quiet">Already on Clarity Share with another device? <Link to="/link">Link this browser</Link></p>
          <p className="quiet">Room chat disappears when the room ends. Group messages and DMs are saved on this server, {window.location.host}.</p>
        </form>}
    </StartCard>
  );
}

function YourCode({ onDone }: { onDone: () => void }) {
  const { displayName } = useSessionState(identityStore);
  const phone = usePhone();
  const heading = useStepFocus();
  return (
    <div className="first-run__step">
      <h2 ref={heading} tabIndex={-1}>Welcome, <bdi>{displayName}</bdi></h2>
      <p>This is your friend code. Friends need it to add you.</p>
      <FriendCode />
      <p className="quiet">{phone ? 'You always find it in Friends.' : 'You always find it next to your name, at the lower left.'}</p>
      <Button size="lg" variant="primary" onClick={onDone}>Go to Home</Button>
    </div>
  );
}

/** Without a profile nobody can tell who you are, and rooms do not ask. */
function GuestsOnly() {
  return (
    <div className="first-run__step">
      <Banner tone="warning">This browser can’t keep a profile, because it’s too old or blocks site data. Rooms you’re invited to still work here. Friends, groups and calls don’t.</Banner>
      <ButtonLink to="/welcome" size="lg" variant="primary">Continue as guest</ButtonLink>
    </div>
  );
}
