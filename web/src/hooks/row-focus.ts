import { touchFirst } from './use-media';

const CONTROL = ':is(button, input, select, a[href]):not(:disabled)';

/** Keeps the keyboard in a list when the row that had it goes away, such as
 * someone who was just unbanned. It moves on to the row that takes its place, or
 * to the last one. After the only row that a search found, it goes back to the
 * search above the list. Without one, `useKeptFocus` takes over. Give it as the
 * `ref` of the element whose children are the rows. */
export function keepFocusInRows(list: HTMLElement | null) {
  if (!list) return;
  /** The row with the focus, or with what had it when it went away. */
  let row: Element | undefined;
  const rowOf = (node: Node | null) => [...list.children].find(child => child.contains(node));
  const enter = (event: FocusEvent) => { row = rowOf(event.target as Node); };
  // Focus that goes elsewhere, or that the user drops, is none of the list's business.
  const leave = () => queueMicrotask(() => { if (row?.isConnected && !row.contains(document.activeElement)) row = undefined; });
  const removed = new MutationObserver(records => {
    // A list in a new order moves its rows, which are then still here.
    if (!row || row.isConnected) return;
    const gone = row;
    row = undefined;
    if (document.activeElement !== document.body) return;
    const { nextSibling, previousSibling } = records.find(({ removedNodes }) => [...removedNodes].includes(gone)) ?? {};
    for (const near of [nextSibling, previousSibling]) {
      const control = near instanceof Element && near.isConnected ? near.querySelector<HTMLElement>(CONTROL) : undefined;
      if (control) return control.focus({ preventScroll: true });
    }
    // With a finger, nobody needs the focus, and it would open the keyboard.
    if (!touchFirst()) list.parentElement?.querySelector<HTMLElement>(':scope > * > [role="searchbox"]')?.focus({ preventScroll: true });
  });
  list.addEventListener('focusin', enter);
  list.addEventListener('focusout', leave);
  removed.observe(list, { childList: true });
  return () => {
    removed.disconnect();
    list.removeEventListener('focusin', enter);
    list.removeEventListener('focusout', leave);
  };
}
