import { IDLE, longPressTransition, type LongPressEvent } from './long-press-machine';
import type { Point } from './popup-machine';

const LONG_PRESS_MS = 500;

/**
 * Hears a finger that rests on an element, until the signal aborts. `act` gets the place of the
 * finger. The click that follows the lift does nothing then, and neither does the menu that the
 * browser opens by itself. Where one such element is inside another, only the inner one hears it.
 */
export function onLongPress(element: HTMLElement, act: (at: Point) => void, signal: AbortSignal) {
  // Lets the stylesheet keep the browser's own long press menu and text selection away.
  element.dataset.longPress = '';
  let press = IDLE;
  let timer = 0;
  const send = (event: LongPressEvent) => {
    const before = press;
    press = longPressTransition(press, event);
    if (press === before) return;
    // A slider under the finger must not move then.
    element.dataset.longPress = press.kind === 'opened' ? 'opened' : '';
    window.clearTimeout(timer);
    if (press.kind === 'resting') {
      const { ticket } = press;
      timer = window.setTimeout(() => send({ kind: 'due', ticket }), LONG_PRESS_MS);
    } else if (press.kind === 'opened' && before.kind === 'resting') {
      act(before.at);
    }
  };
  /** A popup is inside the element in the page, so the element hears its events too. */
  const own = ({ target }: Event) => (target as Element).closest('[data-long-press], [popover]') === element;
  const at = ({ clientX, clientY }: PointerEvent) => ({ x: clientX, y: clientY });

  element.addEventListener('pointerdown', (event) => {
    if (!own(event)) return;
    const touch = event.pointerType === 'touch' && event.isPrimary;
    send({ kind: 'down', at: at(event), touch, ticket: Symbol() });
  }, { signal });
  element.addEventListener('pointermove', (event) => send({ kind: 'move', at: at(event) }), { signal });
  element.addEventListener('pointerup', () => send({ kind: 'end' }), { signal });
  element.addEventListener('pointercancel', () => send({ kind: 'end' }), { signal });
  // The lift would move focus from what opened to what is under the finger, and close it.
  element.addEventListener('touchend', (event) => {
    if (press.kind === 'opened' && own(event) && event.cancelable) event.preventDefault();
  }, { signal });
  element.addEventListener('click', (event) => {
    if (press.kind === 'opened' && own(event)) {
      event.preventDefault();
      event.stopPropagation();
    }
    send({ kind: 'click' });
  }, { capture: true, signal });
  element.addEventListener('contextmenu', (event) => {
    if (press.kind === 'idle' || !own(event)) return;
    event.preventDefault();
    // Android reports its own long press this way. The lift must still not click.
    if (press.kind === 'resting') send({ kind: 'due', ticket: press.ticket });
  }, { signal });
  signal.addEventListener('abort', () => window.clearTimeout(timer));
}
