import type { Gif, GifPage } from '@/generated/protocol';

/** Why a page did not come: there were too many searches for now, or something
 * else went wrong. */
export type Trouble = 'busy' | 'failed';

/**
 * The GIFs for some words, or what is popular without any, page after page.
 * - `typing` waits until the words stand still. The GIFs for other words are
 *   gone at once, so what is on screen always belongs to the words in the field.
 * - `loading` waits for a page.
 * - `more` has another page to ask for.
 * - `end` has them all. If there are none, nothing was found.
 * - `busy` was refused and asks again after a while. It says so until there is
 *   a page.
 * - `failed` did not get the page, and waits for someone to try again.
 * An answer names the state that asked for it, and counts only while that is
 * still the current one. A page can repeat a GIF, because what is popular
 * changes in between, or bring nothing at all, because the server leaves out
 * what it cannot use. After a few of those in a row the search ends. No
 * terminal state.
 */
export type GifSearchState = { words: string; gifs: readonly Gif[] } & (
  | { kind: 'typing' | 'end' }
  | { kind: 'loading' | 'more' | Trouble; page: number; /** Pages in a row that brought nothing new. */ vain: number });

export type GifSearchEvent =
  | { kind: 'typed'; words: string }
  | { kind: 'search' | 'more' | 'again' }
  | { kind: 'answered'; to: GifSearchState; answer: GifPage | Trouble };

export const popular: GifSearchState = { kind: 'loading', words: '', gifs: [], page: 1, vain: 0 };

/** Every page counts as a search, and there are only so many in a minute. */
const VAIN = 3;

export function gifSearchTransition(state: GifSearchState, event: GifSearchEvent): GifSearchState {
  switch (event.kind) {
    case 'typed': return event.words === state.words ? state : { kind: 'typing', words: event.words, gifs: [] };
    case 'search': return state.kind === 'typing' ? { ...state, kind: 'loading', page: 1, vain: 0 } : state;
    case 'more': return state.kind === 'more' ? { ...state, kind: 'loading' } : state;
    case 'again': return state.kind === 'busy' || state.kind === 'failed' ? { ...state, kind: 'loading' } : state;
    case 'answered': {
      const { answer } = event;
      if (state !== event.to || (state.kind !== 'loading' && state.kind !== 'busy')) return state;
      if (typeof answer === 'string') return { ...state, kind: answer };
      const { words } = state;
      const all = [...state.gifs, ...answer.gifs];
      const gifs = all.filter(({ name }, index) => all.findIndex(gif => gif.name === name) === index);
      const vain = gifs.length > state.gifs.length ? 0 : state.vain + 1;
      return answer.next && vain < VAIN ? { kind: 'more', words, gifs, page: answer.next, vain } : { kind: 'end', words, gifs };
    }
  }
}

/** What the server takes to search for: at most 80 characters on one line. */
export const searchWords = (text: string) =>
  Array.from(text.replace(/[\s\p{Cc}]+/gu, ' ').trim()).slice(0, 80).join('').trimEnd();
