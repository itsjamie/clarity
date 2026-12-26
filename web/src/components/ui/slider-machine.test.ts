import { fingerTransition, UP, type Finger } from './slider-machine';

const at = { x: 100, y: 40 };
const resting: Finger = { kind: 'resting', at };
const sliding: Finger = { kind: 'sliding' };
const move = (x: number, y: number) => ({ kind: 'move', at: { x: at.x + x, y: at.y + y } } as const);

describe('fingerTransition', () => {
  it('waits for what a finger will do, and leaves a mouse to the browser', () => {
    expect(fingerTransition(UP, { kind: 'down', at, touch: true })).toEqual(resting);
    expect(fingerTransition(UP, { kind: 'down', at, touch: false })).toBe(UP);
    expect(fingerTransition(UP, move(30, 0))).toBe(UP);
  });

  it('slides once the finger goes along the slider, and then wherever it goes', () => {
    expect(fingerTransition(resting, move(9, 0))).toBe(resting);
    expect(fingerTransition(resting, move(16, 7))).toEqual(sliding);
    expect(fingerTransition(resting, move(-16, -7))).toEqual(sliding);
    expect(fingerTransition(sliding, move(0, 90))).toBe(sliding);
  });

  it('waits on while the finger goes up or down, even at a slant', () => {
    expect(fingerTransition(resting, move(3, 60))).toBe(resting);
    expect(fingerTransition(resting, move(16, -14))).toBe(resting);
  });

  it('is over when the finger lifts, or when the browser takes it to scroll', () => {
    expect(fingerTransition(resting, { kind: 'end' })).toBe(UP);
    expect(fingerTransition(sliding, { kind: 'end' })).toBe(UP);
  });

  it('starts over with every press', () => {
    const next = { x: 5, y: 5 };
    expect(fingerTransition(sliding, { kind: 'down', at: next, touch: true })).toEqual({ kind: 'resting', at: next });
    expect(fingerTransition(sliding, { kind: 'down', at: next, touch: false })).toBe(UP);
  });
});
