import { useEffect, type KeyboardEvent as KeyPress, type RefObject } from 'react';
import { isTyping } from '@/components/room/typing';
import type { Sight } from '../../session/readings';

/** By how many pages a key goes on. Tab stays where it is. */
const pages: Record<string, number | undefined> = { Tab: 0, PageUp: -1, PageDown: 1 };

/** Keys that work the history from anywhere. Page Up and Page Down turn it
 * while the cursor stays in the message box. On a message the focus goes along.
 * Tab leads to a message that is on screen, however far someone read back. What
 * floats or scrolls around the focus comes first. */
export function useHistoryKeys(scroller: RefObject<HTMLElement | null>, turn: (by: number) => void, seen: () => Sight | undefined, touch: (id: string) => void) {
  useEffect(() => {
    const press = (event: KeyboardEvent) => {
      const by = pages[event.key];
      const list = scroller.current;
      if (by === undefined || !list || event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      const from = event.target as Element;
      const inside = list.contains(from);
      const messages = [...list.querySelectorAll<HTMLElement>('[data-message]')];
      const place = (id?: string) => messages.findIndex(message => message.dataset.message === id);
      if (!by) {
        const sight = seen();
        const stop = messages.findIndex(message => message.tabIndex === 0);
        if (!inside && sight && (stop < place(sight.first) || stop > place(sight.last))) touch(sight.last);
        return;
      }
      if (event.shiftKey || (inside && isTyping(from))) return;
      for (let node: Element | null = from; node && node !== list; node = node.parentElement) {
        if (node.matches('[popover], dialog') || scrolls(node)) return;
      }
      event.preventDefault();
      turn(by);
      if (inside) goTo(messages[place(by < 0 ? seen()?.first : seen()?.last)]);
    };
    window.addEventListener('keydown', press);
    return () => window.removeEventListener('keydown', press);
  }, [scroller, seen, touch, turn]);
}

/** Up and Down go from one message to the next, once one has focus. */
export function moveBetween(event: KeyPress<HTMLElement>) {
  const target = event.target as HTMLElement;
  if (!target.dataset.message || !['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return;
  const messages = [...event.currentTarget.querySelectorAll<HTMLElement>('[data-message]')];
  const index = messages.indexOf(target);
  event.preventDefault();
  goTo(messages[event.key === 'Home' ? 0 : event.key === 'End' ? messages.length - 1
    : Math.min(messages.length - 1, Math.max(0, index + (event.key === 'ArrowUp' ? -1 : 1)))]);
}

function goTo(message?: HTMLElement) {
  message?.focus({ preventScroll: true });
  // With the focus alone, Firefox leaves one that shows in part as it is.
  message?.scrollIntoView?.({ block: 'nearest' });
}

function scrolls(node: Element) {
  return node.scrollHeight > node.clientHeight + 1 && /auto|scroll/u.test(getComputedStyle(node).overflowY);
}
