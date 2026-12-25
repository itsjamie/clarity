import type { ChannelMessage } from '@/generated/protocol';

/** Whether a line was on screen. Above, someone has to go up to it. */
type Sight = 'unknown' | 'above' | 'seen';

/**
 * The line that says "New" in the history on screen.
 * None has no line. Unread stands above the first unread message, and moves
 * along when another device read some of them or older ones come in. It goes
 * when nothing is unread anymore. Read stays where it was after this window
 * read to the end by itself, so that someone still finds where the new messages
 * begin. It holds everything up to `through`.
 * Messages that arrive while someone watches the end get no line. A later one
 * that nobody watches moves a read line down to it. Writing something, or asking
 * to mark everything as read, takes any line away. No terminal state.
 * A line starts with an unknown sight wherever it moves. Once it was seen, it
 * stays seen. News about the sight of a line that moved on changes nothing.
 */
export type NewLine =
  | { kind: 'none' }
  | { kind: 'unread'; id: string; sight: Sight }
  | { kind: 'read'; id: string; sight: Sight; through: string };

export type NewLineEvent =
  | { kind: 'page'; messages: readonly ChannelMessage[]; watched: boolean }
  | { kind: 'sight'; id: string; sight: 'above' | 'seen' }
  | { kind: 'reached'; through: string }
  | { kind: 'clear' };

export const noLine: NewLine = { kind: 'none' };

export function newLineTransition(line: NewLine, event: NewLineEvent): NewLine {
  switch (event.kind) {
    case 'clear': return noLine;
    case 'sight': return line.kind === 'none' || line.id !== event.id || line.sight === 'seen' ? line : { ...line, sight: event.sight };
    case 'reached': return line.kind === 'none' ? line : { kind: 'read', id: line.id, sight: line.sight, through: event.through };
    case 'page': {
      const { messages, watched } = event;
      const from = line.kind === 'read' ? messages.findIndex(message => message.id === line.through) + 1 : 0;
      const first = messages.slice(from).find(message => message.unread)?.id;
      if (line.kind === 'unread' && first === undefined) return noLine;
      if (first === undefined || (line.kind === 'unread' ? first === line.id : watched)) return line;
      return { kind: 'unread', id: first, sight: 'unknown' };
    }
  }
}

/** Looking for the line ends here, however many are unread. */
const far = 300;

/** Whether the first unread message is further up than the page goes. The end
 * must not count as read before it is known, because then nobody can tell. */
export function beginsHigher(line: NewLine, { messages, hasOlder }: { messages: readonly ChannelMessage[]; hasOlder: boolean }, you: string) {
  return line.kind === 'unread' && hasOlder && messages.length < far && !!messages.find(({ author }) => author !== you)?.unread;
}

/** How many messages of others are new, for someone who has not seen where they begin. */
export function newFurtherUp(line: NewLine, messages: readonly ChannelMessage[], you: string) {
  if (line.kind === 'none' || line.sight !== 'above') return 0;
  const from = messages.findIndex(({ id }) => id === line.id);
  const to = line.kind === 'read' ? messages.findIndex(({ id }) => id === line.through) + 1 : messages.length;
  return from < 0 ? 0 : messages.slice(from, to).filter(({ author }) => author !== you).length;
}
