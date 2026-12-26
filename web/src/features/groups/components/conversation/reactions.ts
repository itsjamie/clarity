import type { ChannelMessage } from '@/generated/protocol';
import { fiveReactions } from '@/lib/emoji/emoji-list';
import type { Wish } from '../../session/channel-machine';

/** How many different emoji the server takes under one message. */
const MOST = 20;
/** How many people a hint names. */
const NAMED = 8;

/** One emoji under a message. */
export interface ShownReaction {
  emoji: string;
  mine: boolean;
  /** Who else chose it, first come first. Older servers tell only how many. */
  others: readonly string[] | number;
  /** The server does not have it like this yet, or it goes in a moment. */
  pending?: boolean;
}

/** What someone can do with the reactions of one message. */
export interface Reacting {
  shown: readonly ShownReaction[];
  /** The server knows only five, and one for each person. */
  few: boolean;
  /** It takes no other emoji. Those that are there can still be joined. */
  full: boolean;
  toggle: (emoji: string) => void;
}

export const countOf = ({ mine, others }: ShownReaction) => Number(mine) + (typeof others === 'number' ? others : others.length);
export const isFull = (shown: readonly ShownReaction[]) => shown.filter(reaction => countOf(reaction) > 0).length >= MOST;

/** Every emoji under a message in the order of the server, as it will be once
 * the server has these wishes. A new one stands at the end. One that nobody has
 * anymore keeps its place until the server knows, so a second press on it hits.
 * The five of an older server have places of their own. */
export function shownReactions({ emojiReactions, reactions = [] }: ChannelMessage, you: string, wishes: readonly Wish[]): ShownReaction[] {
  const shown = emojiReactions
    ? emojiReactions.map(({ emoji, by }): ShownReaction => ({ emoji, mine: by.includes(you), others: by.filter(code => code !== you) }))
    : Object.entries(fiveReactions).map(([word, emoji]): ShownReaction => {
      const { count = 0, mine = false } = reactions.find(({ reaction }) => reaction === word) ?? {};
      return { emoji, mine, others: count - Number(mine) };
    });
  const wish = (at: number, mine: boolean) => { if (shown[at]!.mine !== mine) shown[at] = { ...shown[at]!, mine, pending: true }; };
  for (const { emoji, active } of wishes) {
    // Everyone has one reaction there, so a new one takes the place of another.
    if (active && !emojiReactions) shown.forEach((_, at) => wish(at, false));
    const at = shown.findIndex(reaction => reaction.emoji === emoji);
    if (at >= 0) wish(at, active);
    else if (active) shown.push({ emoji, mine: true, others: [], pending: true });
  }
  return shown.filter(reaction => reaction.pending || countOf(reaction) > 0);
}

/** The same while someone presses them: everything stays in its place, also what
 * nobody has anymore. Otherwise a second press hits whatever moves there. */
export function steady(shown: readonly ShownReaction[], places: readonly string[]): ShownReaction[] {
  const kept = places.map(emoji => shown.find(reaction => reaction.emoji === emoji) ?? { emoji, mine: false, others: [], pending: true });
  return [...kept, ...shown.filter(({ emoji }) => !places.includes(emoji))];
}

/** Who reacted, you first: names, and how many more there are. */
export function whoReacted({ mine, others }: ShownReaction, nameOf: (code: string) => string): string[] {
  const you = mine ? ['You'] : [];
  if (typeof others === 'number') {
    const [one, more] = mine ? ['other', 'others'] : ['person', 'people'];
    return others === 0 ? you : [...you, others + ' ' + (others === 1 ? one : more)];
  }
  const names = [...you, ...others.map(nameOf)];
  return names.length > NAMED ? [...names.slice(0, NAMED), names.length - NAMED + ' more'] : names;
}
