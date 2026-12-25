import { useLayoutEffect, useRef, type RefObject } from 'react';
import { returnFocus } from '@/components/ui/focus';
import { Tooltip } from '@/components/ui/tooltip';
import { emojiName } from '@/lib/emoji/emoji-list';
import { listFormat } from '../../names';
import { AddReaction } from './add-reaction';
import { countOf, whoReacted, type Reacting, type ShownReaction } from './reactions';
import { useTabStop } from './tab-stop';
import type { People } from './use-people';

interface ReactionChipsProps {
  shown: readonly ShownReaction[];
  people: People;
  /** Missing in an archive, where they only show. */
  reacting?: Reacting;
  /** The message around them. */
  over: RefObject<HTMLElement | null>;
}

/** Who reacted how. Yours stand out, and a press adds or takes back yours. */
export function ReactionChips({ shown, people, reacting, over }: ReactionChipsProps) {
  const tabIndex = useTabStop();
  const pressed = useRef<string>(undefined);
  useLayoutEffect(() => {
    if (!pressed.current || shown.some(({ emoji }) => emoji === pressed.current)) return;
    pressed.current = undefined;
    // The chip went away with the last reaction, and the focus with it.
    if (document.activeElement === document.body) returnFocus(over.current);
  }, [over, shown]);
  if (shown.length === 0) return null;
  return (
    <ul className="reactions" aria-label="Reactions">
      {shown.map(reaction => {
        const { emoji, mine, pending } = reaction;
        const count = countOf(reaction);
        const who = whoReacted(reaction, code => people.find(code).name);
        // An older server may know no more than the number.
        const known = count > 0 && (mine || typeof reaction.others !== 'number');
        const words = emojiName(emoji) + ', ' + count + (known ? ': ' + listFormat.format(mine ? ['you', ...who.slice(1)] : who) : '');
        const content = <><span aria-hidden="true">{emoji}</span> {count}</>;
        const hint = <span className="reactions__who"><span className="reactions__large">{emoji}</span> <span>
          {listFormat.formatToParts(who).map(({ type, value }, index) => type === 'element' ? <bdi key={index}>{value}</bdi> : value)}
        </span></span>;
        return <li key={emoji}>
          <Tooltip hold label={hint} off={count === 0}>
            {reacting ? <button type="button" tabIndex={tabIndex} className="reactions__chip" data-pending={pending || undefined} aria-pressed={mine} aria-label={words}
              onClick={() => {
                pressed.current = emoji;
                reacting.toggle(emoji);
              }}>{content}</button>
              : <span className="reactions__chip" data-mine={mine || undefined}><span className="sr-only">{words}</span><span aria-hidden="true">{content}</span></span>}
          </Tooltip>
        </li>;
      })}
      {reacting && <li className="reactions__add"><AddReaction reacting={reacting} side="bottom" align="start" /></li>}
    </ul>
  );
}
