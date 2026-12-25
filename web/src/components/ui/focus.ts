let quiet = false;

/**
 * Runs something that moves focus by itself, such as a dialog that opens or closes. Tooltips stay
 * away: nobody asked for one.
 */
export function moveFocusQuietly(move: () => void): void {
  quiet = true;
  try {
    move();
  } finally {
    quiet = false;
  }
}

/** Whether the focus event being handled comes from `moveFocusQuietly`. */
export function isQuietFocus(): boolean {
  return quiet;
}

let borrowed = false;

/**
 * Does something in a field that needs the focus for it, and leaves the focus where it was. What
 * closes when it loses the focus stays open.
 */
export function borrowFocus(field: HTMLElement, act: () => void): void {
  const before = document.activeElement;
  borrowed = true;
  try {
    moveFocusQuietly(() => {
      field.focus({ preventScroll: true });
      act();
      if (before instanceof HTMLElement) before.focus({ preventScroll: true });
    });
  } finally {
    borrowed = false;
  }
}

/** Whether the focus is only away for a moment, for `borrowFocus`. */
export function isBorrowedFocus(): boolean {
  return borrowed;
}

/** Gives focus back to the control that opened something, if it is still there. */
export function returnFocus(to: HTMLElement | null): void {
  if (to?.isConnected) moveFocusQuietly(() => to.focus({ preventScroll: true }));
}

/** For a control in a dialog that goes away once it is pressed. The keyboard goes on from the title. */
export function focusTitle(from: HTMLElement) {
  from.closest('dialog')!.querySelector('h2')!.focus();
}
