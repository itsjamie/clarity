import { WATCH_LIMIT } from '@/features/voice/share-view-machine';
import type { VoiceSnapshot } from '@/features/voice/voice-engine';
import type { CallPerson } from './call-people';
import type { Load } from './stage-layout';

/** What a tile offers about the screen that someone shares. */
export type Offer = { kind: 'none' }
  /** You watch it in a window of its own. */
  | { kind: 'window'; id: string }
  /** Instead of names the screens that can make room, when you watch as many as you can. */
  | { kind: 'watch'; id: string; instead: { id: string; name: string }[] };

export function offerOf(person: Pick<CallPerson, 'identity'>, { screens, participants }: Pick<VoiceSnapshot, 'screens' | 'participants'>, popped: string | undefined): Offer {
  const screen = screens.find(item => item.identity === person.identity);
  if (!screen) return { kind: 'none' };
  if (screen.watching) return screen.id === popped ? { kind: 'window', id: screen.id } : { kind: 'none' };
  const watched = screens.filter(item => item.watching);
  return { kind: 'watch', id: screen.id, instead: watched.length < WATCH_LIMIT ? []
    : watched.map(({ id, identity }) => ({ id, name: participants.find(item => item.identity === identity)?.name ?? identity })) };
}

/** The quiet line below a name. */
export function noteOf(person: CallPerson, offer: Offer, alone: boolean) {
  if (offer.kind === 'window') return 'In its own window';
  if (alone) return 'Nobody else is here.';
  return person.pushToTalk && !person.deafened ? 'Push to talk' : undefined;
}

export function loadOf({ screen }: Pick<CallPerson, 'screen'>, offer: Offer, note: string | undefined): Load {
  if (offer.kind === 'window') return 'window';
  if (offer.kind === 'watch') return 'offer';
  return screen ? 'live' : note ? 'note' : 'name';
}
