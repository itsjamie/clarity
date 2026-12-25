/** Search opens with empty text and the first result selected. Editing
 * returns to the first result. A pointer or an arrow key selects a result by
 * its id, because results move while the palette is open. When the selected
 * one is gone, the first one takes its place. Join enters link entry, which is
 * also where the palette starts when something asks for a link.
 * Rejection preserves the input until the next edit. Clear edits the current
 * field to empty. Back resets search from nested link entry. Cancel closes
 * the overlay and discards its state. Link entry never retains a selection. */
export type Palette =
  | { kind: 'search'; query: string; selected?: string }
  | { kind: 'link' | 'invalid'; query: string };

type Event =
  | { kind: 'edit'; query: string }
  | { kind: 'select'; id: string }
  | { kind: 'join' | 'reject' | 'back' };

export function openPalette(entry: 'search' | 'link'): Palette {
  return { kind: entry, query: '' };
}

export function paletteTransition(state: Palette, event: Event): Palette {
  switch (event.kind) {
    case 'edit':
      return state.kind === 'search'
        ? { kind: 'search', query: event.query }
        : { kind: 'link', query: event.query };
    case 'select':
      return state.kind === 'search' && state.selected !== event.id ? { ...state, selected: event.id } : state;
    case 'join':
      return state.kind === 'search' ? openPalette('link') : state;
    case 'reject':
      return state.kind === 'link' ? { kind: 'invalid', query: state.query } : state;
    case 'back':
      return openPalette('search');
  }
}

/** The position of the selected result among those on screen. */
export function selectedIndex(state: Palette, items: readonly { id: string }[]): number {
  const id = state.kind === 'search' ? state.selected : undefined;
  return Math.max(0, items.findIndex(item => item.id === id));
}
