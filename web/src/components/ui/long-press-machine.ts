import type { Point } from './popup-machine';

/**
 * A finger on something that has a context menu.
 *
 * - `idle`: no finger is resting on it.
 * - `resting`: one finger went down at `at` and stayed there. The menu opens when `ticket` falls due.
 * - `opened`: the menu opened under the finger. The click that follows the lift must do nothing.
 *
 * Moving further than a finger trembles, lifting early, or the browser taking the touch to scroll
 * returns to `idle`. Any new press starts over, so a swallowed click is never left waiting for a
 * later one. `due` counts only with the ticket of the current rest. There is no terminal state.
 */
export type LongPress =
  | { kind: 'idle' }
  | { kind: 'resting'; at: Point; ticket: symbol }
  | { kind: 'opened' };

export type LongPressEvent =
  | { kind: 'down'; at: Point; touch: boolean; ticket: symbol }
  | { kind: 'move'; at: Point }
  | { kind: 'end' }
  | { kind: 'due'; ticket: symbol }
  | { kind: 'click' };

export const IDLE: LongPress = { kind: 'idle' };

const TREMBLE = 10;

export function longPressTransition(press: LongPress, event: LongPressEvent): LongPress {
  switch (event.kind) {
    case 'down':
      return event.touch ? { kind: 'resting', at: event.at, ticket: event.ticket } : IDLE;
    case 'move':
      return press.kind === 'resting' &&
        Math.hypot(event.at.x - press.at.x, event.at.y - press.at.y) > TREMBLE
        ? IDLE
        : press;
    case 'end':
      return press.kind === 'resting' ? IDLE : press;
    case 'due':
      return press.kind === 'resting' && press.ticket === event.ticket ? { kind: 'opened' } : press;
    case 'click':
      return IDLE;
  }
}
