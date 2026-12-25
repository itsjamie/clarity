import {
  useCallback, useEffect, useId, useReducer,
  type KeyboardEvent, type MouseEvent, type RefObject,
} from 'react';

import { onLongPress } from './long-press';
import { CLOSED, popupTransition, type PopupEntry, type Point } from './popup-machine';

/** Spread onto the control that opens a menu or popover. */
export interface PopupTrigger {
  id: string;
  'aria-haspopup': 'menu' | 'dialog';
  'aria-expanded': boolean;
  'aria-controls': string | undefined;
  onClick: (event: MouseEvent<HTMLElement>) => void;
  onKeyDown?: (event: KeyboardEvent<HTMLElement>) => void;
}

/** The open state of a menu or popover, and the props that connect its trigger to it. */
export function usePopup(
  haspopup: 'menu' | 'dialog',
  contextFor?: RefObject<HTMLElement | null>,
  beside?: RefObject<HTMLElement | null>,
) {
  const [popup, dispatch] = useReducer(popupTransition, CLOSED);
  const id = useId();
  const panelId = `${id}-panel`;
  const close = useCallback(() => dispatch({ kind: 'close' }), []);
  const summon = useCallback((over: HTMLElement, at: Point, entry: PopupEntry) => {
    const box = over.getBoundingClientRect();
    const point = { x: at.x - box.left, y: at.y - box.top };
    dispatch({ kind: 'summon', over, point, entry, origin: focusedOr(over) });
  }, []);
  useContextRequest(contextFor, summon);

  const trigger: PopupTrigger = {
    id: `${id}-trigger`,
    'aria-haspopup': haspopup,
    'aria-expanded': popup.kind === 'open',
    'aria-controls': popup.kind === 'open' ? panelId : undefined,
    onClick(event) {
      // A click made with Enter or Space has no click count.
      const entry = event.detail === 0 ? 'first' : 'panel';
      const trigger = event.currentTarget;
      // The control of a row is as large as its words, but it answers for the whole row.
      const anchor = beside?.current ?? trigger.closest<HTMLElement>('.ui-nav-row') ?? undefined;
      dispatch({ kind: 'toggle', trigger, anchor, entry });
    },
  };
  if (haspopup === 'menu') {
    trigger.onKeyDown = (event) => {
      if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
      event.preventDefault();
      const entry = event.key === 'ArrowDown' ? 'first' : 'last';
      dispatch({ kind: 'toggle', trigger: event.currentTarget, entry });
    };
  }
  return { popup, trigger, panelId, close };
}

/** What has focus now, or the first control in `over` when nothing does. */
function focusedOr(over: HTMLElement): HTMLElement | null {
  const focused = document.activeElement;
  if (focused instanceof HTMLElement && focused !== document.body) return focused;
  const control = 'a[href], button, [tabindex]';
  return over.matches(control) ? over : over.querySelector<HTMLElement>(control);
}

/** Listens for a right click, a long press or the Menu key over an element. */
function useContextRequest(
  target: RefObject<HTMLElement | null> | undefined,
  summon: (over: HTMLElement, at: Point, entry: PopupEntry) => void,
) {
  useEffect(() => {
    const element = target?.current;
    if (!element) return;
    const abort = new AbortController();
    onLongPress(element, (at) => summon(element, at, 'panel'), abort.signal);
    element.addEventListener('contextmenu', (event) => {
      // A finger opened something already.
      if (event.defaultPrevented) return;
      const from = event.target as Element;
      // The browser can open and copy a link. The link of a row is the row itself.
      const link = from.closest('a[href]:not(.ui-nav-row__main)');
      if (event.button === 2 && element.contains(link)) return;
      event.preventDefault();
      // The popup is inside the element in the page, so the element hears its events too.
      if (element.contains(from.closest('[popover]'))) return;
      const at = { x: event.clientX, y: event.clientY };
      summon(element, at, event.button === 2 || event.ctrlKey ? 'panel' : 'first');
    }, { signal: abort.signal });
    return () => abort.abort();
  }, [target, summon]);
}
