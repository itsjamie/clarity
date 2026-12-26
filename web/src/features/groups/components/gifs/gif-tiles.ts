import type { Cell, View } from '@/components/ui/picker-cells';
import type { Gif } from '@/generated/protocol';

const GAP = 8;
/** A column is at least this wide, but there are always two. */
const COLUMN = 180;
/** Most that move at once. */
const AT_ONCE = 4;

/** Where GIFs lie in columns, from `top` on. Each one goes to the column that
 * ends highest, so more of them at the end never move those before. Only very
 * wide and very high ones do not show all of them. */
export function layTiles(gifs: readonly Pick<Gif, 'width' | 'height'>[], width: number, top = 0) {
  const columns = Math.max(2, Math.floor((width + GAP) / (COLUMN + GAP)));
  const side = (width + GAP) / columns - GAP;
  const ends = Array.from({ length: columns }, () => top);
  const cells = gifs.map(({ width, height }): Cell => {
    const end = Math.min(...ends);
    const column = ends.indexOf(end);
    const cell = { left: column * (side + GAP), top: end, width: side, height: Math.round(side * Math.min(1.6, Math.max(0.4, height / width))) };
    ends[column] = end + cell.height + GAP;
    return cell;
  });
  return { cells, height: Math.max(...ends) };
}

/** Which tiles move: the one that someone points at, and those on screen whose
 * GIF has no small picture, from the top. With `calm` nothing moves by itself. */
export function movingTiles(gifs: readonly Gif[], cells: readonly Cell[], view: View, { pointed, calm }: { pointed?: number; calm: boolean }): Set<number> {
  const seen = ({ top, height }: Cell) => top < view.top + view.height && top + height > view.top;
  const alone = calm ? [] : gifs.flatMap(({ still }, index) => !still && index !== pointed && seen(cells[index]!) ? index : []);
  return new Set([...(pointed === undefined ? [] : [pointed]), ...alone].slice(0, AT_ONCE));
}
