import { useCallback, useEffect, useReducer, useRef, type RefObject } from 'react';

import { stageBarTransition } from './stage-bar-machine';
import { isTyping } from './typing';

const HIDE_MS = 3_000;

/**
 * Hides the bar while nobody needs it, as long as it lies over a picture. Returns whether it is
 * hidden, and what a finger on the picture does. One of several pictures passes itself, and only
 * what happens on it counts. Its bar then leaves with the pointer.
 */
export function useStageBar(
  overPicture: boolean, box: RefObject<HTMLElement | null>, picture?: RefObject<HTMLElement | null>,
) {
  const [bar, dispatch] = useReducer(stageBarTransition, { kind: 'shown', since: 0 });
  const latest = useRef(bar);
  useEffect(() => { latest.current = bar; }, [bar]);

  useEffect(() => {
    if (!overPicture) return;
    const stir = () => dispatch({ kind: 'activity', now: performance.now() });
    const abort = new AbortController();
    const target: EventTarget = picture?.current ?? window;
    const on = <T extends Event>(type: string, listener: (event: T) => void) =>
      target.addEventListener(type, listener as (event: Event) => void, { signal: abort.signal });
    stir();
    on<PointerEvent>('pointermove', (event) => { if (event.pointerType !== 'touch') stir(); });
    on<KeyboardEvent>('keydown', (event) => { if (!isTyping(event.target)) stir(); });
    if (picture) {
      on<FocusEvent>('focusin', (event) => { if ((event.target as Element).matches(':focus-visible')) stir(); });
      on<PointerEvent>('pointerleave', (event) => {
        if (event.pointerType === 'touch' || latest.current.kind === 'hidden') return;
        dispatch({ kind: 'due', since: latest.current.since, inUse: isInUse(box.current), now: performance.now() });
      });
    }
    return () => abort.abort();
  }, [box, overPicture, picture]);

  useEffect(() => {
    if (!overPicture || bar.kind === 'hidden') return;
    const { since } = bar;
    const timer = window.setTimeout(() => {
      dispatch({ kind: 'due', since, inUse: isInUse(box.current), now: performance.now() });
    }, HIDE_MS);
    return () => window.clearTimeout(timer);
  }, [bar, box, overPicture]);

  const tap = useCallback(() => dispatch({ kind: 'tap', now: performance.now() }), []);
  return { hidden: overPicture && bar.kind === 'hidden', tap };
}

/** The pointer rests on it, the keyboard is in it, or one of its menus is open. */
function isInUse(bar: HTMLElement | null): boolean {
  if (!bar) return false;
  // A finger leaves its hover behind.
  const hovered = window.matchMedia('(hover: hover)').matches && bar.matches(':hover');
  return hovered || bar.querySelector(':focus-visible, [aria-haspopup][aria-expanded="true"]') !== null;
}
