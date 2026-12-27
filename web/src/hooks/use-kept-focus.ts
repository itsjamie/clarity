import { useEffect } from 'react';

/** Keeps the keyboard in the page when the control that had it goes away, such
 * as the row of a deleted channel. What is around it takes over, such as the
 * message of a button, or else the heading of the pane, unless whoever removed
 * the control moves focus to a better place. */
export function useKeptFocus() {
  useEffect(() => {
    let last: Element | null = null;
    /** What can have focus around it, the closest first. */
    let around: HTMLElement[] = [];
    let waiting: ReturnType<typeof setTimeout> | undefined;
    const enter = (event: FocusEvent) => {
      last = event.target as Element;
      around = [];
      // The main landmark is a skip target. Its heading names the page when a row goes away.
      for (let node = last.parentElement; node; node = node.parentElement) if (node.matches('[tabindex]:not(main)')) around.push(node);
    };
    // Focus that the user drops, such as with a press on the background, stays dropped.
    const leave = () => queueMicrotask(() => { if (last?.isConnected && document.activeElement !== last) last = null; });
    const removed = new MutationObserver(() => {
      if (!last || last.isConnected) return;
      last = null;
      clearTimeout(waiting);
      waiting = setTimeout(() => {
        if (document.activeElement !== document.body) return;
        const next = around.find(node => node.isConnected) ?? document.querySelector<HTMLElement>('main h1');
        next?.focus({ preventScroll: true });
      }, 50);
    });
    document.addEventListener('focusin', enter);
    document.addEventListener('focusout', leave);
    removed.observe(document.body, { childList: true, subtree: true });
    return () => {
      clearTimeout(waiting);
      removed.disconnect();
      document.removeEventListener('focusin', enter);
      document.removeEventListener('focusout', leave);
    };
  }, []);
}
