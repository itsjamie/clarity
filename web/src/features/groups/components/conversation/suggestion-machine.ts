/**
 * The list that a word in the message box opens: @ offers people, and a colon
 * offers emoji.
 * Text reads the word before the cursor. An @ at its start opens the list with
 * what follows as the search. A colon does so once two letters follow, so a
 * time, an address and a smile in letters leave it closed. Moving the cursor
 * away, a space, or a character that the search cannot have closes it. Move
 * goes through what is on offer and wraps around. The choice is a friend code
 * or an emoji, so one that comes or goes never changes what Enter picks.
 * Without a choice of its own the first one counts. Dismiss closes the list for
 * this one word, until the cursor leaves it. Close is for when something was
 * picked. No terminal state.
 */
export type Suggestions =
  | { kind: 'closed' }
  | { kind: 'open'; sign: Sign; start: number; search: string; choice?: string }
  | { kind: 'dismissed'; start: number };

type Sign = '@' | ':';

export type SuggestionEvent =
  | { kind: 'text'; body: string; cursor: number }
  | { kind: 'move'; by: 1 | -1; options: readonly string[] }
  | { kind: 'point'; option: string }
  | { kind: 'dismiss' | 'close' };

const closed = { kind: 'closed' } as const;
/** What can follow each sign. */
const searches: Record<Sign, RegExp> = { '@': /^[^@]*$/u, ':': /^\p{L}{2}[\p{L}\p{N}_+-]*$/u };

export function suggestionTransition(state: Suggestions, event: SuggestionEvent): Suggestions {
  switch (event.kind) {
    case 'text': {
      const [, sign, search] = (/(?:^|\s)([@:])(\S*)$/u.exec(event.body.slice(0, event.cursor)) ?? []) as [string?, Sign?, string?];
      if (!sign || search === undefined) return state.kind === 'closed' ? state : closed;
      const start = event.cursor - search.length - 1;
      if (state.kind === 'dismissed' && state.start === start) return state;
      if (!searches[sign].test(search)) return state.kind === 'closed' ? state : closed;
      if (state.kind === 'open' && state.start === start && state.sign === sign) return state.search === search ? state : { ...state, search };
      return { kind: 'open', sign, start, search };
    }
    case 'move': {
      const { options, by } = event;
      if (state.kind !== 'open' || options.length === 0) return state;
      const index = options.indexOf(chosen(state, options)!);
      return { ...state, choice: options[(index + by + options.length) % options.length] };
    }
    case 'point':
      return state.kind === 'open' ? { ...state, choice: event.option } : state;
    case 'dismiss':
      return state.kind === 'open' ? { kind: 'dismissed', start: state.start } : state;
    case 'close':
      return closed;
  }
}

/** What Enter picks. */
export function chosen(state: Suggestions, options: readonly string[]) {
  return state.kind === 'open' && state.choice !== undefined && options.includes(state.choice) ? state.choice : options[0];
}

/** The word between two colons, once someone types the second one. Text that
 * comes in one piece, such as from the clipboard, stays as it is. */
export function betweenColons(before: string, after: string, cursor: number) {
  const typed = after.slice(0, cursor);
  if (!typed.endsWith(':') || typed.slice(0, -1) + after.slice(cursor) !== before) return undefined;
  const [, word] = /(?:^|\s):([^\s:]+):$/u.exec(typed) ?? [];
  return word === undefined ? undefined : { start: cursor - word.length - 2, word };
}
