import { isNear, moveInCells, type Cell } from './picker-cells';

/** Two sections with four on a line: seven emoji, a heading, and five more. */
const even: Cell[] = [
  ...Array.from({ length: 7 }, (_, index) => cell(index % 4, Math.floor(index / 4) * 40)),
  ...Array.from({ length: 5 }, (_, index) => cell(index % 4, 112 + Math.floor(index / 4) * 40)),
];
function cell(column: number, top: number): Cell {
  return { left: column * 40, top, width: 40, height: 40 };
}

/** Two columns of pictures, each as tall as it is. */
const pictures: Cell[] = [
  { left: 0, top: 0, width: 160, height: 90 },
  { left: 168, top: 0, width: 160, height: 200 },
  { left: 0, top: 98, width: 160, height: 160 },
  { left: 168, top: 208, width: 160, height: 60 },
  { left: 0, top: 266, width: 160, height: 90 },
];

describe('moveInCells', () => {
  it.each([
    ['ArrowRight', 0, 1],
    ['ArrowLeft', 1, 0],
    // On to the next line and back.
    ['ArrowRight', 3, 4],
    ['ArrowLeft', 4, 3],
    ['ArrowRight', 6, 7],
    ['ArrowLeft', 0, 0],
    ['ArrowRight', 11, 11],
    ['ArrowDown', 1, 5],
    ['ArrowUp', 5, 1],
    // A short line is not skipped, and neither is a heading in the way.
    ['ArrowDown', 3, 6],
    ['ArrowDown', 5, 8],
    ['ArrowUp', 8, 5],
    ['ArrowUp', 10, 6],
    ['ArrowDown', 11, 11],
    ['ArrowUp', 2, 'search'],
    ['Home', 9, 0],
    ['End', 1, 11],
    ['Enter', 1, null],
    ['a', 1, null],
  ])('goes with %s from %i to %s', (key, from, to) => {
    expect(moveInCells(even, from, key, 100)).toBe(to);
  });

  it('turns pages by what fits, but always goes on', () => {
    expect(moveInCells(even, 1, 'PageDown', 120)).toBe(8);
    expect(moveInCells(even, 1, 'PageDown', 60)).toBe(5);
    expect(moveInCells(even, 1, 'PageDown', 10)).toBe(5);
    expect(moveInCells(even, 1, 'PageDown', 1000)).toBe(11);
    expect(moveInCells(even, 9, 'PageUp', 80)).toBe(6);
    // Unlike Up, it never leaves the list.
    expect(moveInCells(even, 1, 'PageUp', 80)).toBe(1);
  });

  it('stays in a column of pictures, and goes across to the one beside it', () => {
    expect(moveInCells(pictures, 0, 'ArrowDown', 100)).toBe(2);
    expect(moveInCells(pictures, 2, 'ArrowDown', 100)).toBe(4);
    expect(moveInCells(pictures, 4, 'ArrowUp', 100)).toBe(2);
    expect(moveInCells(pictures, 1, 'ArrowDown', 100)).toBe(3);
    // More of the first one is beside it.
    expect(moveInCells(pictures, 2, 'ArrowRight', 100)).toBe(1);
    expect(moveInCells(pictures, 3, 'ArrowLeft', 100)).toBe(2);
    expect(moveInCells(pictures, 1, 'ArrowUp', 100)).toBe('search');
  });
});

it('counts what is up to one screen away as near', () => {
  const view = { top: 1000, width: 160, height: 300 };
  const near = (top: number) => isNear({ left: 0, top, width: 40, height: 40 }, view);
  expect([659, 661, 1100, 1599, 1601].map(near)).toEqual([false, true, true, true, false]);
});
