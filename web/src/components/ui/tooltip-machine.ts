/**
 * The hint beside one control.
 *
 * - `hidden`: nothing is planned.
 * - `waiting`: the pointer rests on the control. The hint opens when `ticket` falls due.
 * - `shown`: the hint is visible, because the pointer or keyboard focus is on the control, or
 *   because a finger rested on it or found it off.
 * - `leaving`: the pointer left. The hint closes when `ticket` falls due, unless the pointer
 *   comes back or reaches the hint first.
 *
 * A control that comes to a pointer at rest gets `enter` only once that moves. A pointer on its way
 * to a control under the hint sends `dismiss`.
 *
 * A `warm` pointer comes straight from another hint, so it does not wait. Focus shows the hint at
 * once and keeps it while the pointer comes and goes. So does `hold`, a finger that rested there
 * or pressed a control that is off, and the finger may go. `dismiss` is Esc, a press anywhere or a
 * click, and hides it until the pointer, focus or a finger arrives again. `due` counts only with the
 * ticket of the current state, so a timer from an earlier visit changes nothing. There is no
 * terminal state.
 */
export type Hint =
  | { kind: 'hidden' }
  | { kind: 'waiting'; ticket: symbol }
  | { kind: 'shown'; by: 'pointer' | 'focus' | 'hold' }
  | { kind: 'leaving'; ticket: symbol };

export type HintEvent =
  | { kind: 'enter'; ticket: symbol; warm: boolean }
  | { kind: 'leave'; ticket: symbol }
  | { kind: 'due'; ticket: symbol }
  | { kind: 'focus' | 'hold' }
  | { kind: 'blur' }
  | { kind: 'dismiss' };

export const HIDDEN: Hint = { kind: 'hidden' };

export function hintTransition(hint: Hint, event: HintEvent): Hint {
  switch (event.kind) {
    case 'enter':
      if (hint.kind === 'leaving') return { kind: 'shown', by: 'pointer' };
      if (hint.kind !== 'hidden') return hint;
      return event.warm
        ? { kind: 'shown', by: 'pointer' }
        : { kind: 'waiting', ticket: event.ticket };
    case 'leave':
      if (hint.kind === 'waiting') return HIDDEN;
      return hint.kind === 'shown' && hint.by === 'pointer'
        ? { kind: 'leaving', ticket: event.ticket }
        : hint;
    case 'due':
      if (hint.kind === 'waiting' && hint.ticket === event.ticket) {
        return { kind: 'shown', by: 'pointer' };
      }
      return hint.kind === 'leaving' && hint.ticket === event.ticket ? HIDDEN : hint;
    case 'focus':
    case 'hold':
      return { kind: 'shown', by: event.kind };
    case 'blur':
      return hint.kind === 'shown' && hint.by === 'focus' ? HIDDEN : hint;
    case 'dismiss':
      return HIDDEN;
  }
}
