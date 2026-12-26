/** The places beside a message, filled or free. */
export type Places = readonly (string | undefined)[];

/**
 * What the panel of emoji is for right now.
 * Picking looks for an emoji. Editing chooses the quick reactions: every place
 * holds one or is free, and nothing moves when one is taken out. Fill takes the
 * first free place, unless the emoji has one or none is free. Empty frees one.
 * Both go by the text of the search. Edit begins with what was chosen before,
 * and done leads back to every section. What is chosen counts at once, so there
 * is nothing to lose when the panel closes. No terminal state.
 */
export type EmojiPanelState =
  | { kind: 'picking'; text: string }
  | { kind: 'editing'; text: string; places: Places };

export type EmojiPanelEvent =
  | { kind: 'search'; text: string }
  | { kind: 'edit'; places: number; chosen: readonly string[] }
  | { kind: 'fill'; emoji: string }
  | { kind: 'empty'; place: number }
  | { kind: 'done' };

export function emojiPanelTransition(state: EmojiPanelState, event: EmojiPanelEvent): EmojiPanelState {
  switch (event.kind) {
    case 'search':
      return state.text === event.text ? state : { ...state, text: event.text };
    case 'edit':
      return state.kind === 'editing' ? state
        : { kind: 'editing', text: '', places: Array.from({ length: event.places }, (_, place) => event.chosen[place]) };
    case 'fill': {
      if (state.kind !== 'editing' || state.places.includes(event.emoji)) return state;
      return isFull(state.places) ? state : withPlace(state, state.places.indexOf(undefined), event.emoji);
    }
    case 'empty':
      return state.kind === 'editing' && state.places[event.place] ? withPlace(state, event.place) : state;
    case 'done':
      return state.kind === 'editing' ? { kind: 'picking', text: '' } : state;
  }
}

export const isFull = (places: Places) => !places.includes(undefined);
export const chosenIn = (places: Places) => places.filter(emoji => emoji !== undefined);

function withPlace(state: Extract<EmojiPanelState, { kind: 'editing' }>, place: number, emoji?: string): EmojiPanelState {
  return { ...state, places: state.places.map((other, index) => index === place ? emoji : other) };
}
