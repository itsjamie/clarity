import { useMemo } from 'react';
import type { VoiceSnapshot } from '@/features/voice/voice-engine';
import type { GroupSnapshot } from '@/generated/protocol';
import type { Size } from '@/hooks/use-size';
import { inPlace } from '../../calls';
import { callPeople, type CallPerson } from './call-people';
import { loadOf, noteOf, offerOf, type Offer } from './offer';
import { runningShare, type RunningShare } from './own-share-words';
import { floating, type ScreenWindows } from './screen-window-machine';
import { planStage, type StagePlan } from './stage-layout';

const common = 16 / 9;

export interface Entry {
  person: CallPerson; offer: Offer; note: string | undefined;
  /** What you share yourself, when it has no other place. */
  own: RunningShare | undefined;
}

export interface Scene {
  plan: StagePlan;
  /** Everyone, or everyone else while your own shared screen stands for you. */
  people: Entry[];
  /** Who stands in the bar when the stage has no place for people. */
  bar: { shown: Entry[]; more: number };
  popped: ScreenWindows;
}

/** What someone takes up in the bar, with the gap to the next one. */
const barWidth = ({ offer, own }: Entry) => own ? 72 : offer.kind === 'none' ? 44 : offer.kind === 'watch' ? 108 : 172;

/** Those who fit into so much of the bar. Whoever shares a screen comes first,
 * and the last place is for the number of the others. */
export function inBar(people: Entry[], room: number) {
  const sorted = [...people].sort((a, b) => Number(!!b.person.screen) - Number(!!a.person.screen));
  let left = room;
  const fitting = sorted.filter(entry => (left -= barWidth(entry)) >= 0).length;
  const shown = fitting < sorted.length ? sorted.slice(0, Math.max(1, fitting - 1)) : sorted;
  return { shown, more: sorted.length - shown.length };
}

/** Who and what is on the stage, and where. People stand in the same order as in the sidebar. */
export function useScene({ snapshot, group, you, size, ratios, popped }: {
  snapshot: VoiceSnapshot | undefined; group: GroupSnapshot | undefined; you: string; size: Size;
  ratios: Record<string, number>; popped: ScreenWindows;
}): Scene | undefined {
  return useMemo(() => {
    if (!snapshot) return undefined;
    const pictures = snapshot.screens.filter(screen => screen.watching && !floating(popped.get(screen.id)));
    const sharing = runningShare(snapshot.sharing);
    const own = pictures.length === 0 && !!sharing;
    const met = callPeople(snapshot);
    const everyone = group ? inPlace(met, person => person.name, group, you) : met;
    const people = everyone.filter(person => !(own && person.local)).map(person => {
      const offer = offerOf(person, snapshot, popped);
      return { person, offer, note: noteOf(person, offer, everyone.length === 1), own: person.local ? sharing : undefined };
    });
    // The controls stand in the middle of the bar.
    const bar = inBar(people, (size.width - 252) / 2 - 24);
    const plan = planStage(size, {
      ratios: pictures.map(screen => Math.min(4, Math.max(0.4, ratios[screen.id] ?? common))),
      own, people: people.map(({ person, offer, note }) => loadOf(person, offer, note)), bar: size.width < 760 ? 'none' : bar.more > 0 ? 'some' : 'all',
    });
    return { plan, people, bar, popped };
  }, [group, popped, ratios, size, snapshot, you]);
}
