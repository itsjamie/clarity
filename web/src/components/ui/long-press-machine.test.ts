import { IDLE, longPressTransition, type LongPress } from './long-press-machine';

const ticket = Symbol('current');
const at = { x: 100, y: 40 };
const resting: LongPress = { kind: 'resting', at, ticket };
const opened: LongPress = { kind: 'opened' };

describe('longPressTransition', () => {
  it('waits while a finger rests, then opens', () => {
    expect(longPressTransition(IDLE, { kind: 'down', at, touch: true, ticket })).toEqual(resting);
    expect(longPressTransition(resting, { kind: 'due', ticket })).toEqual(opened);
  });

  it('leaves a mouse to its right button', () => {
    expect(longPressTransition(IDLE, { kind: 'down', at, touch: false, ticket })).toBe(IDLE);
  });

  it('forgives a trembling finger, but not a moving one', () => {
    expect(longPressTransition(resting, { kind: 'move', at: { x: 106, y: 48 } })).toBe(resting);
    expect(longPressTransition(resting, { kind: 'move', at: { x: 100, y: 51 } })).toBe(IDLE);
  });

  it('gives up when the finger lifts early or the page takes the touch to scroll', () => {
    expect(longPressTransition(resting, { kind: 'end' })).toBe(IDLE);
  });

  it('stays open through the lift, and uses up the click that follows it', () => {
    expect(longPressTransition(opened, { kind: 'move', at: { x: 0, y: 0 } })).toBe(opened);
    expect(longPressTransition(opened, { kind: 'end' })).toBe(opened);
    expect(longPressTransition(opened, { kind: 'click' })).toBe(IDLE);
  });

  it('starts over with every press', () => {
    const next = Symbol('next');
    expect(longPressTransition(opened, { kind: 'down', at, touch: true, ticket: next }))
      .toEqual({ kind: 'resting', at, ticket: next });
    expect(longPressTransition(opened, { kind: 'down', at, touch: false, ticket: next })).toBe(IDLE);
  });

  it('ignores a timer from an earlier press', () => {
    for (const press of [IDLE, resting, opened]) {
      expect(longPressTransition(press, { kind: 'due', ticket: Symbol('old') })).toBe(press);
    }
  });

  it('ignores everything else while no finger rests', () => {
    expect(longPressTransition(IDLE, { kind: 'move', at })).toBe(IDLE);
    expect(longPressTransition(IDLE, { kind: 'end' })).toBe(IDLE);
    expect(longPressTransition(IDLE, { kind: 'click' })).toBe(IDLE);
  });
});
