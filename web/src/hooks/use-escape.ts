import { useEffect } from 'react';

/** Runs on Esc, for a page that Esc leaves. A dialog, a menu and a field come
 * first, so one press closes one thing. */
export function useEscape(leave: () => void): void {
  useEffect(() => {
    const listen = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented || document.querySelector('dialog[open]') ||
          (event.target as Element).closest?.('input, textarea, select')) return;
      leave();
    };
    window.addEventListener('keydown', listen);
    return () => window.removeEventListener('keydown', listen);
  }, [leave]);
}
