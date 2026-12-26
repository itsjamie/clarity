/** Pointer moves closer together than this count as one. */
const SETTLE_MS = 400;

/**
 * The control bar over the picture in theatre and full screen. It hides itself after a while.
 *
 *   hidden --activity | tap--> shown
 *   shown  --activity-->       shown, for the full time again
 *   shown  --tap-->            hidden       (a finger on the picture)
 *   shown  --due(since)-->     hidden, or shown again while it is in use
 *
 * `since` identifies the wait. A timer that belongs to an earlier one changes nothing. In use means
 * the pointer rests on the bar, the keyboard is in it, or one of its menus is open. The room runs
 * this only while the bar lies over a picture. No terminal state.
 */
export type StageBar = { kind: 'shown'; since: number } | { kind: 'hidden' };

export type StageBarEvent =
  | { kind: 'activity' | 'tap'; now: number }
  | { kind: 'due'; since: number; inUse: boolean; now: number };

export function stageBarTransition(bar: StageBar, event: StageBarEvent): StageBar {
  switch (event.kind) {
    case 'activity':
      if (bar.kind === 'shown' && event.now - bar.since < SETTLE_MS) return bar;
      return { kind: 'shown', since: event.now };
    case 'tap':
      return bar.kind === 'shown' ? { kind: 'hidden' } : { kind: 'shown', since: event.now };
    case 'due':
      if (bar.kind === 'hidden' || bar.since !== event.since) return bar;
      return event.inUse ? { kind: 'shown', since: event.now } : { kind: 'hidden' };
  }
}
