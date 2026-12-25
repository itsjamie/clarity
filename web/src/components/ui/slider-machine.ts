import type { Point } from './popup-machine';

/**
 * A finger on a slider. It may be there to scroll the page, so it moves nothing at first.
 *
 * - `up`: there is none, or the browser took it to scroll. A mouse and the keyboard move the slider
 *   the way the browser does.
 * - `resting`: it went down at `at`. Lifting now is a tap, and sets the slider to that place.
 * - `sliding`: it went along the slider, which follows it until it lifts.
 *
 * Any new press starts over. There is no terminal state.
 */
export type Finger =
  | { kind: 'up' }
  | { kind: 'resting'; at: Point }
  | { kind: 'sliding' };

export type FingerEvent =
  | { kind: 'down'; at: Point; touch: boolean }
  | { kind: 'move'; at: Point }
  | { kind: 'end' };

export const UP: Finger = { kind: 'up' };

const TREMBLE = 10;

export function fingerTransition(finger: Finger, event: FingerEvent): Finger {
  switch (event.kind) {
    case 'down':
      return event.touch ? { kind: 'resting', at: event.at } : UP;
    case 'move': {
      if (finger.kind !== 'resting') return finger;
      const along = Math.abs(event.at.x - finger.at.x);
      // A slanting one may still turn out to scroll.
      return along > TREMBLE && along > 2 * Math.abs(event.at.y - finger.at.y) ? { kind: 'sliding' } : finger;
    }
    case 'end':
      return UP;
  }
}
