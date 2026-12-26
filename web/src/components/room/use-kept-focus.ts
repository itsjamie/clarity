import { useEffect, useLayoutEffect, useRef, type RefObject } from 'react';

import { returnFocus } from '@/components/ui/focus';

/**
 * A button often goes away because it did its job: "Share screen" once the screen is shared. Focus
 * would then fall to the page, so it goes to the fallback, and the keyboard goes on from there.
 */
export function useKeptFocus(root: RefObject<HTMLElement | null>, fallback: () => HTMLElement | null) {
  const last = useRef<EventTarget | null>(null);
  useEffect(() => {
    const node = root.current;
    if (!node) return;
    const note = (event: FocusEvent) => { last.current = event.target; };
    node.addEventListener('focusin', note);
    return () => node.removeEventListener('focusin', note);
  }, [root]);
  // After every render, because any of them may take the control away.
  useLayoutEffect(() => {
    const lost = last.current;
    if (!(lost instanceof HTMLElement) || lost.isConnected || document.activeElement !== document.body) return;
    const to = fallback();
    // Leaving theatre brings the header back only with the next render.
    if (!to) return;
    last.current = null;
    returnFocus(to);
  });
}
