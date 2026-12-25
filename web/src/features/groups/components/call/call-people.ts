import type { VoiceSnapshot } from '@/features/voice/voice-engine';

export type CallPerson = VoiceSnapshot['participants'][number] & {
  /** The screen they share, if they do. */
  screen?: 'live' | 'paused';
  /** They hear nobody. Only your own is known here. */
  deafened?: true;
  /** They hold a key to talk. Only your own is known here. */
  pushToTalk?: true;
};

/** Everyone in the call. The server signs `name`, which is their friend code. */
export function callPeople({ participants, screens, sharing, deafened, pushToTalk }:
  Pick<VoiceSnapshot, 'participants' | 'screens' | 'sharing' | 'deafened' | 'pushToTalk'>): CallPerson[] {
  return participants.map(person => {
    const shared = screens.find(item => item.identity === person.identity);
    const own = sharing.kind === 'live' || sharing.kind === 'paused' ? sharing.kind : undefined;
    const screen = person.local ? own : shared && (shared.paused ? 'paused' : 'live');
    return { ...person, ...(screen && { screen }),
      ...(person.local && deafened && { deafened }), ...(person.local && pushToTalk && { pushToTalk }) };
  });
}
