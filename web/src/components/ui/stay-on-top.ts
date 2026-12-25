import { moveFocusQuietly } from './focus';

/**
 * Keeps a popover or a modal dialog open when it moves in the page. A list that gets a new order
 * moves its rows, and with them whatever opened from them. The browser then takes that off the top
 * layer and drops the focus in it. This calls `show` before anybody sees the layer go, and gives
 * the focus back. Returns the cleanup.
 */
export function stayOnTop(layer: HTMLElement, show: () => void): () => void {
  const shown = layer instanceof HTMLDialogElement ? ':modal' : ':popover-open';
  let focused: HTMLElement | null = null;
  const enter = (event: FocusEvent) => { focused = event.target as HTMLElement; };
  const moved = new MutationObserver(() => {
    if (!layer.isConnected || layer.matches(shown)) return;
    const last = focused;
    moveFocusQuietly(() => {
      show();
      last?.focus({ preventScroll: true });
    });
  });
  if (layer.contains(document.activeElement)) focused = document.activeElement as HTMLElement;
  layer.addEventListener('focusin', enter);
  moved.observe(document.body, { childList: true, subtree: true });
  return () => {
    moved.disconnect();
    layer.removeEventListener('focusin', enter);
  };
}
