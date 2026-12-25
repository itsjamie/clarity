/** Where something to pick lies in the list of a picker, in pixels from its upper left corner. */
export interface Cell {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** The part of the list that is on screen. */
export interface View {
  top: number;
  width: number;
  height: number;
}

/**
 * The cell that a key leads to from another one, `'search'` for the field above the list, or null
 * for a key that means nothing here. Left and Right go along the line, and at its end on to the
 * next one. Up and Down go to whatever is closest that way, so columns of pictures with different
 * heights work as well as even lines. Page Up and Page Down go on by up to `page` pixels.
 */
export function moveInCells(cells: readonly Cell[], from: number, key: string, page: number): number | 'search' | null {
  const last = cells.length - 1;
  switch (key) {
    case 'ArrowLeft':
      return beside(cells, from, -1) ?? Math.max(0, from - 1);
    case 'ArrowRight':
      return beside(cells, from, 1) ?? Math.min(last, from + 1);
    case 'ArrowUp':
      return closest(cells, from, -1) ?? 'search';
    case 'ArrowDown':
      return closest(cells, from, 1) ?? from;
    case 'PageUp':
      return turn(cells, from, -1, page);
    case 'PageDown':
      return turn(cells, from, 1, page);
    case 'Home':
      return 0;
    case 'End':
      return last;
    default:
      return null;
  }
}

/** Whether a cell is on screen, or so close that it will be soon. */
export function isNear({ top, height }: Cell, view: View): boolean {
  return top < view.top + 2 * view.height && top + height > view.top - view.height;
}

/** The next one on the same line. */
function beside(cells: readonly Cell[], from: number, step: 1 | -1): number | undefined {
  const { left, top, height } = cells[from]!;
  return best(cells, (cell) => {
    const away = (cell.left - left) * step;
    const shared = Math.min(top + height, cell.top + cell.height) - Math.max(top, cell.top);
    return away > 0 && shared > 0 ? away - shared : undefined;
  });
}

/** The closest one above or below. Height counts more, so a short line is not skipped. */
function closest(cells: readonly Cell[], from: number, step: 1 | -1): number | undefined {
  const { left, top, width, height } = cells[from]!;
  return best(cells, (cell) => {
    const away = step > 0 ? cell.top - top - height : top - cell.top - cell.height;
    const aside = Math.abs(cell.left + cell.width / 2 - left - width / 2);
    return away >= 0 ? away * 10 + aside : undefined;
  });
}

function turn(cells: readonly Cell[], from: number, step: 1 | -1, page: number): number {
  let at = from;
  for (;;) {
    const next = closest(cells, at, step);
    if (next === undefined || (at !== from && Math.abs(cells[next]!.top - cells[from]!.top) > page)) return at;
    at = next;
  }
}

/** The one with the lowest score. Those without a score do not count. */
function best(cells: readonly Cell[], score: (cell: Cell) => number | undefined): number | undefined {
  let found: number | undefined;
  let lowest = Infinity;
  cells.forEach((cell, index) => {
    const points = score(cell);
    if (points === undefined || points >= lowest) return;
    found = index;
    lowest = points;
  });
  return found;
}
