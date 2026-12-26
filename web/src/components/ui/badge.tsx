import { countWords, shownCount } from './count-words';
import { Icon } from './icon';

interface BadgeProps {
  /** Nothing is shown for zero. */
  count: number;
  /**
   * `unread` is a light pill, and `dot` says "something new" without a number. The others are red,
   * because they are for you: a `mention`, a `direct` message, a `request`, or all of these together
   * as `waiting`.
   */
  kind?: 'unread' | 'mention' | 'direct' | 'request' | 'waiting' | 'dot';
}

/** How much is waiting. Screen readers hear "3 unread" or "1 mention". */
export function Badge({ count, kind = 'unread' }: BadgeProps) {
  if (count <= 0) return null;
  return (
    <span className={`ui-badge ui-badge--${kind === 'unread' || kind === 'dot' ? kind : 'mention'}`}>
      {kind !== 'dot' && <span aria-hidden="true">{shownCount(count)}</span>}
      <span className="sr-only">{kind === 'dot' ? 'Unread' : countWords(count, kind === 'direct' ? 'unread' : kind)}</span>
    </span>
  );
}

/**
 * Someone has a room open there. The screen in it tells it from a number, also without its green.
 * Whatever it stands on says it in words.
 */
export function RoomBadge() {
  return <span className="ui-badge ui-badge--room" aria-hidden="true"><Icon name="monitor" size={12} /></span>;
}
