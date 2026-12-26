import { StatusIcon } from '@/components/ui/status-icon';
import { StatusPill } from '@/components/ui/status-pill';
import type { CallPerson } from './call-people';

/** What a shared screen does. It says the same wherever someone stands. In a
 * narrow place the longer word would leave no room for their name. */
export function SharePill({ screen, narrow }: Pick<CallPerson, 'screen'> & { narrow?: boolean }) {
  if (!screen) return null;
  if (screen === 'live') return <StatusPill tone="live">LIVE</StatusPill>;
  return narrow ? <StatusIcon icon="pause" label="Paused" tone="warning" /> : <StatusPill tone="warning">Paused</StatusPill>;
}

/** Why nobody hears them, or why you do not. */
export function MicState({ person }: { person: Pick<CallPerson, 'deafened' | 'muted' | 'locallyMuted'> }) {
  const { deafened, muted, locallyMuted } = person;
  return <>
    {locallyMuted && <StatusIcon icon="speaker-off" label="Muted for you" />}
    {deafened ? <StatusIcon icon="headphones-off" label="Deafened" /> : muted && <StatusIcon icon="mic-off" label="Muted" />}
  </>;
}

/** Both, at the end of a row with their name. */
export function PersonState({ person }: { person: CallPerson }) {
  return <><SharePill screen={person.screen} /><MicState person={person} /></>;
}
