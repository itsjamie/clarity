import { act, fireEvent } from '@testing-library/react';

const FOCUSABLE = 'button:not(:disabled), input:not(:disabled), select, textarea, a[href], [tabindex]';

let clientX = 0;

/** The mouse comes to something and rests there. */
export function point(target: Element) {
  const mouse = { pointerType: 'mouse' };
  fireEvent.pointerEnter(target, mouse);
  fireEvent.pointerMove(target, mouse);
}

/**
 * A press with the mouse, and the focus it moves. `fireEvent.click` alone looks like Enter or Space
 * on a focused control, which menus and tooltips treat differently.
 *
 * Nothing has a place here. So every press gets one of its own, or it would be the second one of
 * someone who presses twice.
 */
export function press(target: Element, { button = 0 } = {}) {
  const mouse = { pointerType: 'mouse', isPrimary: true, button, detail: 1, clientX: clientX += 100 };
  fireEvent.pointerDown(target, mouse);
  if (fireEvent.mouseDown(target, mouse)) {
    const focusable = target.closest<HTMLElement>(FOCUSABLE);
    act(() => {
      if (focusable) focusable.focus();
      else (document.activeElement as HTMLElement | null)?.blur();
    });
  }
  fireEvent.pointerUp(target, mouse);
  fireEvent.mouseUp(target, mouse);
  if (button === 0) fireEvent.click(target, mouse);
  else fireEvent.contextMenu(target, mouse);
}
