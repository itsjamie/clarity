import { useEffect } from 'react';

const APP = 'Clarity Share';

/** Tells where you are in the browser tab, such as "#general, Weekend crew".
 * Without a title it leaves the tab to whatever else is on screen. */
export function usePageTitle(...parts: (string | undefined)[]): void {
  const title = parts.filter(Boolean).join(', ');
  useEffect(() => {
    if (!title) return;
    document.title = `${title} · ${APP}`;
    return () => { document.title = APP; };
  }, [title]);
}
