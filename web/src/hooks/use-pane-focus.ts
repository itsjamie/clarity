import { useEffect, useRef } from 'react';
import { useLocation } from 'react-router-dom';

/** Moves focus to the heading of a pane that opens, so the keyboard and screen
 * readers follow. A field of the pane that already has focus keeps it, and the
 * first page of a tab leaves focus at the top. Give a pane a key, so another
 * place mounts another pane. A pane beside another leaves the focus alone. */
export function usePaneFocus(beside = false) {
  const heading = useRef<HTMLHeadingElement>(null);
  const { key } = useLocation();
  const stay = useRef(beside || key === 'default');
  useEffect(() => {
    const pane = heading.current?.closest('section');
    if (stay.current || pane?.contains(document.activeElement)) return;
    heading.current?.focus({ preventScroll: true });
  }, []);
  return heading;
}
