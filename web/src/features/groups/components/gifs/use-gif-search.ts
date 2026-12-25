import { useEffect, useReducer } from 'react';
import { searchGifs } from './gif-api';
import { gifSearchTransition, popular } from './gif-search-machine';

/** Searches once nobody has typed for this long. */
const STILL_MS = 300;
/** The server counts the searches of the last minute, so there is room for
 * another one soon. */
const BUSY_MS = 5_000;

/** Searches for GIFs with a pass of the server. The words stay in this state
 * and in the body of a request. */
export function useGifSearch(pass: string) {
  const [state, tell] = useReducer(gifSearchTransition, popular);
  useEffect(() => {
    if (state.kind === 'typing') {
      const timer = window.setTimeout(() => tell({ kind: 'search' }), STILL_MS);
      return () => window.clearTimeout(timer);
    }
    if (state.kind !== 'loading' && state.kind !== 'busy') return;
    const { kind, words: query, page } = state;
    const request = new AbortController();
    const ask = async () => {
      const answer = await searchGifs({ pass, query, page }, request.signal);
      if (!request.signal.aborted) tell({ kind: 'answered', to: state, answer });
    };
    const timer = kind === 'busy' ? window.setTimeout(() => void ask(), BUSY_MS) : void ask();
    return () => {
      window.clearTimeout(timer);
      request.abort();
    };
  }, [state, pass]);
  // The server has started again, and may know more now.
  useEffect(() => tell({ kind: 'again' }), [pass]);
  return [state, tell] as const;
}
