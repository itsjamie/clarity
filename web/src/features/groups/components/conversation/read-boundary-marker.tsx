import { useEffect, useRef } from 'react';
import type { GroupCommand } from '@/generated/protocol';
import { readPoint } from './read-boundary';

type MarkRead = Extract<GroupCommand, { type: 'markRead' }>;

/** Stands after the newest message, and says that it was read once someone can
 * really see it: at the end of the history, in a window that has their
 * attention, and with nothing over it. */
export function ReadBoundary({ command, send }: {
  command: MarkRead; send: (command: MarkRead) => void;
}) {
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const node = end.current;
    const list = node?.closest<HTMLElement>('.history__scroll');
    if (!node || !list) return;
    const viewport = window.visualViewport;
    const cancel = new AbortController();
    const check = () => {
      if (cancel.signal.aborted || document.visibilityState !== 'visible' || !document.hasFocus() ||
          list.scrollHeight - list.scrollTop - list.clientHeight > 1) return;
      const point = readPoint(node.getBoundingClientRect(), viewport ?? {
        offsetLeft: 0, offsetTop: 0, width: window.innerWidth, height: window.innerHeight,
      });
      // Hit testing also excludes clipping by scrolling ancestors and overlays.
      if (point && document.elementFromPoint(point.x, point.y) === node) send(command);
    };
    const options = { signal: cancel.signal, capture: true };
    window.addEventListener('focus', check, options);
    window.addEventListener('scroll', check, options);
    window.addEventListener('resize', check, options);
    viewport?.addEventListener('resize', check, options);
    viewport?.addEventListener('scroll', check, options);
    document.addEventListener('visibilitychange', check, options);
    const observer = new IntersectionObserver(check);
    observer.observe(node);
    const frame = requestAnimationFrame(check);
    return () => {
      cancel.abort();
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [command, send]);
  return <div className="history__boundary" ref={end} aria-hidden="true" />;
}
