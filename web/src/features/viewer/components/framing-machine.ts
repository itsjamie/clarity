import type { DisplayMode } from '@/components/room/video-geometry';

const STEP = 0.25;
export const SMALLEST = 0.5;
export const LARGEST = 2;

/**
 * How the picture sits on the stage.
 *
 *   fit     all of it, as large as it goes
 *   fill    no empty edges, so some of it is cut off
 *   actual  one pixel for one pixel times `zoom`, and the stage scrolls
 *
 *   any         --chosen(mode)-->  that mode, `actual` at 100%
 *   fit | fill  --pressed-->       actual, which remembers where it came from
 *   actual      --pressed-->       where it came from
 *   actual      --zoomed(z)-->     actual at z, in steps between 50% and 200%
 *
 * Two presses end where they began, so a double click may mean something else. No terminal state.
 */
export type Framing =
  | { kind: 'fit' | 'fill' }
  | { kind: 'actual'; zoom: number; from: 'fit' | 'fill' };

export type FramingEvent =
  | { kind: 'chosen'; mode: DisplayMode }
  | { kind: 'pressed' }
  | { kind: 'zoomed'; zoom: number };

export const FIT: Framing = { kind: 'fit' };

export function framingTransition(framing: Framing, event: FramingEvent): Framing {
  switch (event.kind) {
    case 'chosen':
      if (event.mode === framing.kind) return framing;
      return event.mode === 'actual' ? actual(framing) : { kind: event.mode };
    case 'pressed':
      return framing.kind === 'actual' ? { kind: framing.from } : actual(framing);
    case 'zoomed': {
      if (framing.kind !== 'actual') return framing;
      const zoom = Math.min(LARGEST, Math.max(SMALLEST, Math.round(event.zoom / STEP) * STEP));
      return zoom === framing.zoom ? framing : { ...framing, zoom };
    }
  }
}

function actual(framing: Framing): Framing {
  return { kind: 'actual', zoom: 1, from: framing.kind === 'actual' ? framing.from : framing.kind };
}
