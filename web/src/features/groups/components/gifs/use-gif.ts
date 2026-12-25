import { useEffect, useLayoutEffect, useReducer } from 'react';
import { askForGif } from './gif-api';
import { gifTransition, resting, WAITS_MS, type Circumstances, type GifEvent, type GifState } from './gif-machine';

/** What the place of a GIF shows right now, for `GifPicture`. */
export function useGif(name: string, now: Circumstances) {
  const [state, tell] = useReducer((state: GifState, event: GifEvent) => gifTransition(state, event, now), resting);
  const { want, pass, stands, saving } = now;
  useLayoutEffect(() => tell({ kind: 'changed' }), [want, pass, stands, saving]);
  useEffect(() => {
    const wait = state.kind === 'failed' && WAITS_MS[state.asked];
    if (!wait) return;
    const request = new AbortController();
    const timer = window.setTimeout(() => void askForGif(name, state.pass, request.signal).then(answer => {
      if (!request.signal.aborted) tell({ kind: 'answered', to: state, answer });
    }), wait);
    return () => {
      window.clearTimeout(timer);
      request.abort();
    };
  }, [name, state]);
  return [state, tell] as const;
}
