import { HIDDEN, hintTransition, type Hint, type HintEvent } from './tooltip-machine';

const ticket = Symbol('current');
const later = Symbol('later');
const waiting: Hint = { kind: 'waiting', ticket };
const hovered: Hint = { kind: 'shown', by: 'pointer' };
const focused: Hint = { kind: 'shown', by: 'focus' };
const held: Hint = { kind: 'shown', by: 'hold' };
const leaving: Hint = { kind: 'leaving', ticket };

const enter: HintEvent = { kind: 'enter', ticket: later, warm: false };
const leave: HintEvent = { kind: 'leave', ticket: later };

describe('hintTransition', () => {
  it('waits when the pointer arrives, and shows when the wait is over', () => {
    expect(hintTransition(HIDDEN, enter)).toEqual({ kind: 'waiting', ticket: later });
    expect(hintTransition(waiting, { kind: 'due', ticket })).toEqual(hovered);
  });

  it('does not wait when the pointer comes from another hint', () => {
    expect(hintTransition(HIDDEN, { ...enter, warm: true })).toEqual(hovered);
  });

  it('gives up when the pointer leaves early', () => {
    expect(hintTransition(waiting, leave)).toBe(HIDDEN);
  });

  it('stays for a moment, so the pointer can reach it', () => {
    expect(hintTransition(hovered, leave)).toEqual({ kind: 'leaving', ticket: later });
    expect(hintTransition(leaving, enter)).toEqual(hovered);
    expect(hintTransition(leaving, { kind: 'due', ticket })).toBe(HIDDEN);
  });

  it('shows at once on focus, and stays while the pointer comes and goes', () => {
    for (const hint of [HIDDEN, waiting, hovered, held, leaving]) {
      expect(hintTransition(hint, { kind: 'focus' })).toEqual(focused);
    }
    expect(hintTransition(focused, enter)).toBe(focused);
    expect(hintTransition(focused, leave)).toBe(focused);
    expect(hintTransition(focused, { kind: 'blur' })).toBe(HIDDEN);
  });

  it('shows for a finger that rested there, and stays when that finger goes', () => {
    for (const hint of [HIDDEN, waiting, hovered, focused, leaving]) {
      expect(hintTransition(hint, { kind: 'hold' })).toEqual(held);
    }
    for (const event of [enter, leave, { kind: 'blur' }] as const) {
      expect(hintTransition(held, event)).toBe(held);
    }
  });

  it('ignores losing focus when the pointer keeps it open', () => {
    for (const hint of [HIDDEN, waiting, hovered, leaving]) {
      expect(hintTransition(hint, { kind: 'blur' })).toBe(hint);
    }
  });

  it('ignores the pointer arriving or leaving twice', () => {
    expect(hintTransition(waiting, enter)).toBe(waiting);
    expect(hintTransition(hovered, enter)).toBe(hovered);
    expect(hintTransition(HIDDEN, leave)).toBe(HIDDEN);
    expect(hintTransition(leaving, leave)).toBe(leaving);
  });

  it('ignores a timer from an earlier visit', () => {
    for (const hint of [HIDDEN, waiting, hovered, focused, held, leaving]) {
      expect(hintTransition(hint, { kind: 'due', ticket: later })).toBe(hint);
    }
  });

  it('is dismissed from every state', () => {
    for (const hint of [HIDDEN, waiting, hovered, focused, held, leaving]) {
      expect(hintTransition(hint, { kind: 'dismiss' })).toBe(HIDDEN);
    }
  });
});
