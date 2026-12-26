/** The most that lies between the two presses of someone who presses twice. */
const TWICE_MS = 400;
/** Both are this close to each other, in pixels. */
const STILL = 24;

/** Some people press everything twice. When a press takes away what it was on,
 * the second one would go to whatever lies below, or gets the focus instead.
 * Call this with the first one, and the second one does nothing. After anything
 * else that someone does, a press counts again. */
export function ignoreSecondPress(first: { detail: number; clientX?: number; clientY?: number }) {
  const { detail, clientX: x = 0, clientY: y = 0 } = first;
  // A press with a key has no click count. In a text field a space is only a space.
  const again = (event: Event) => detail === 0
    ? event instanceof KeyboardEvent && (event.key === 'Enter' || (event.key === ' ' && !inField(event)))
    : event instanceof MouseEvent && Math.hypot(event.clientX - x, event.clientY - y) < STILL;
  const over = new AbortController();
  for (const type of ['keydown', 'pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click', 'dblclick']) {
    window.addEventListener(type, event => {
      if (!again(event)) return over.abort();
      event.preventDefault();
      event.stopImmediatePropagation();
    }, { capture: true, signal: over.signal });
  }
  // Text can come without a key. What the press itself writes is here before this.
  queueMicrotask(() => window.addEventListener('input', () => over.abort(), { capture: true, signal: over.signal }));
  window.setTimeout(() => over.abort(), TWICE_MS);
}

const inField = ({ target }: Event) => target instanceof Element && target.matches('input, textarea');
