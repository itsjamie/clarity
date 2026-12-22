/** A one-field form starts typing. Submit enters sent until its request
 * settles. Acceptance returns to typing in a new round, which remounts the
 * field empty. A refusal returns to the same round with the text in place.
 * Finish starts a new round at once, for a form that needs no request.
 * There is no terminal state. */
export type Entry = { kind: 'typing' | 'sent'; round: number };
type EntryEvent = { kind: 'submit' | 'finish' } | { kind: 'settle'; busy: boolean; refused: boolean };

export function entryTransition(state: Entry, event: EntryEvent): Entry {
  switch (event.kind) {
    case 'submit': return state.kind === 'typing' ? { ...state, kind: 'sent' } : state;
    case 'finish': return { kind: 'typing', round: state.round + 1 };
    case 'settle':
      if (state.kind === 'typing' || event.busy) return state;
      return { kind: 'typing', round: event.refused ? state.round : state.round + 1 };
  }
}
