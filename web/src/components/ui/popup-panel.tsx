import { useLayoutEffect, useRef, type HTMLAttributes } from 'react';

import { touchFirst } from '@/hooks/use-media';
import { isComposing } from '@/utils/composition';

import { anchorPopup, raisePopup } from './anchor-popup';
import { cx } from './cx';
import { isBorrowedFocus, returnFocus } from './focus';
import { closingPresses, popupOrigins } from './open-popups';
import type { Align, Side } from './place-popup';
import { ClosePopup } from './popup-context';
import type { Point } from './popup-machine';

interface PopupPanelProps extends HTMLAttributes<HTMLDivElement> {
  anchor: HTMLElement;
  /** Where inside the anchor a context menu was asked for. */
  point?: Point | null;
  /** Gets focus back. */
  origin: HTMLElement | null;
  /** The field that this belongs to. It gets the focus instead of `origin`, but not on a touch
   * screen, where a keyboard would come up with it. */
  field?: HTMLElement | null;
  /** Lies along the lower edge of a phone, where its style sheet puts it, and not beside `anchor`. */
  docked?: boolean;
  side: Side;
  align: Align;
  /** The height that it needs to be of use. Without that much room above and below, it goes beside
   * its anchor, or over it. */
  least?: number;
  /** What takes focus on opening. The panel itself when this finds nothing. */
  entry?: (panel: HTMLElement) => HTMLElement | null | undefined;
  onClose: () => void;
}

/** Keys that work the controls inside. Shortcuts and push to talk still reach the page. */
const CONTROL_KEY = /^(?: |Enter|Escape|Tab|Home|End|Arrow.+|Page.+)$/u;

/** How long after a tap its click can come. On an iPhone there is none for a tap on plain words. */
const CLICK_MS = 400;

/**
 * The floating surface behind menus and popovers. Mounted means open: it takes focus, stays beside
 * its anchor, and asks to close on Esc, on a press elsewhere, when focus moves elsewhere, and when
 * the anchor goes out of sight. Its clicks and the keys that work its controls stop here, so
 * whatever it opened from does not react to them.
 *
 * The focus may go back to the control that opened it, and on from there it is elsewhere. When a
 * docked panel goes, the page around it moves. So it waits until a press elsewhere has reached what
 * it was on, and a finger that only scrolls there leaves it open.
 */
export function PopupPanel({
  anchor, point = null, origin, field, docked = false, side, align, least, entry, onClose, onKeyDown, className, children, ...props
}: PopupPanelProps) {
  const panel = useRef<HTMLDivElement>(null);
  const close = () => {
    // Focus would vanish with the panel. After a press elsewhere the browser then moves it on.
    if (panel.current?.contains(document.activeElement)) returnFocus((!touchFirst() && field) || origin);
    onClose();
  };
  const latest = useRef({ close, entry });
  latest.current = { close, entry };

  useLayoutEffect(() => {
    const node = panel.current!;
    popupOrigins.set(node, origin);
    const lost = () => latest.current.close();
    // A context menu opens down and to the right of the pointer, as everywhere else.
    const placement = point
      ? { side: 'bottom', align: 'start', gap: 0, least } as const
      : { side, align, gap: 4, least };
    const lower = docked ? raisePopup(node) : anchorPopup(node, anchor, point, placement, lost);
    (latest.current.entry?.(node) ?? node).focus({ preventScroll: true });

    // A press on the trigger is left to its own click, which closes the panel. The rest of a box
    // around a field is not the trigger.
    const trigger = point ? null : field ? origin : anchor;
    const isElsewhere = ({ target }: Event) => !node.contains(target as Node) && !trigger?.contains(target as Node);
    /** A finger is on something else, and its click is still to come. */
    let pressed = false;
    let wait = 0;
    const press = (event: Event) => {
      if (!isElsewhere(event)) return;
      closingPresses.add(event);
      if (docked) pressed = true;
      else latest.current.close();
    };
    const release = () => {
      if (pressed) wait = window.setTimeout(() => latest.current.close(), CLICK_MS);
    };
    const cancel = () => {
      pressed = false;
      // A long press opened something else.
      if (!node.contains(document.activeElement)) latest.current.close();
    };
    const click = (event: Event) => { if (isElsewhere(event)) latest.current.close(); };
    const leave = (event: Event) => {
      const to = (event as FocusEvent).relatedTarget as Node | null;
      if (to && to !== origin && !node.contains(to) && !pressed && !isBorrowedFocus()) latest.current.close();
    };
    // Focus falls to the page when the focused control is removed or disabled.
    const escape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || (event.target !== document.body && event.target !== origin)) return;
      event.preventDefault();
      event.stopPropagation();
      latest.current.close();
    };
    const over = new AbortController();
    const listen = { capture: true, signal: over.signal };
    document.addEventListener('pointerdown', press, listen);
    document.addEventListener('keydown', escape, listen);
    for (const element of [node, origin]) element?.addEventListener('focusout', leave, listen);
    if (docked) {
      document.addEventListener('pointerup', release, listen);
      document.addEventListener('pointercancel', cancel, listen);
      document.addEventListener('click', click, listen);
    }
    return () => {
      over.abort();
      window.clearTimeout(wait);
      lower();
    };
  }, [anchor, point, origin, field, docked, side, align, least]);

  return (
    <ClosePopup.Provider value={close}>
      <div
        {...props}
        ref={panel}
        popover="manual"
        tabIndex={-1}
        className={cx('ui-layer ui-popup', className)}
        data-docked={docked || undefined}
        onKeyDown={(event) => {
          if (CONTROL_KEY.test(event.key)) event.stopPropagation();
          if (event.key !== 'Escape') return onKeyDown?.(event);
          // An input method drops its suggestion with Esc. That does not leave the panel.
          if (isComposing(event.nativeEvent)) return;
          // Prevented, so a dialog under the panel stays open.
          event.preventDefault();
          close();
        }}
        onClick={(event) => event.stopPropagation()}
      >
        {children}
      </div>
    </ClosePopup.Provider>
  );
}
