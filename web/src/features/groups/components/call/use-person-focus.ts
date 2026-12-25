import { useEffect, useLayoutEffect, useRef, type RefObject } from 'react';
import { returnFocus } from '@/components/ui/focus';

/** The picture of someone, and what stands for them otherwise. Both name the
 * person in `data-who`. */
const placesOf = (root: HTMLElement, who: string) => {
  const all = [...root.querySelectorAll<HTMLElement>('[data-who]')].filter(place => place.dataset.who === who && !place.hidden);
  return { picture: all.find(place => place.tabIndex === -1 && place.matches('figure')), tile: all.find(place => !place.matches('figure')) };
};

/**
 * Focus follows the person. "Watch" goes away once their picture is there, and so
 * does the picture after "Stop watching" or in a window of its own. The keyboard
 * then goes on from what stands for them now. A picture that appears because
 * someone chose it elsewhere, such as on a card in the sidebar, takes focus too.
 */
export function usePersonFocus(root: RefObject<HTMLElement | null>, shown: boolean, watched: readonly string[]) {
  const last = useRef<{ element: HTMLElement; who: string }>(undefined);
  const known = useRef<readonly string[]>([]);
  useEffect(() => {
    const node = root.current;
    if (!node) return;
    const note = ({ target }: FocusEvent) => {
      const who = target instanceof HTMLElement && target.closest<HTMLElement>('[data-who]')?.dataset.who;
      last.current = who ? { element: target, who } : undefined;
    };
    node.addEventListener('focusin', note);
    return () => node.removeEventListener('focusin', note);
  }, [root]);

  useLayoutEffect(() => {
    const node = root.current;
    if (!node || !shown) return;
    const fresh = watched.find(who => !known.current.includes(who));
    known.current = watched;
    const { activeElement } = document;
    const left = last.current;
    const gone = left && (!left.element.isConnected || left.element.closest('[hidden]'));
    const lost = gone && (activeElement === document.body || activeElement === left.element);
    const who = fresh ?? (lost ? left.who : undefined);
    if (who === undefined) return;
    last.current = undefined;
    const { picture, tile } = placesOf(node, who);
    returnFocus(picture ?? tile?.querySelector<HTMLElement>('.person-tile__actions button') ?? tile?.querySelector('button') ?? null);
  });
}
