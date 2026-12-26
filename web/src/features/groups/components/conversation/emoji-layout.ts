import type { Cell, View } from '@/components/ui/picker-cells';
import type { Emoji } from '@/generated/emoji';

/** How tall the heading of a section is. */
export const HEAD = 32;

export interface Section {
  /** Stands above it. Results have none. */
  name: string;
  emoji: readonly Emoji[];
  /** Words on a line of their own while there is no emoji. */
  hint?: string;
}

/** Where a section begins, and which cells are in it. */
export interface Head extends Section { top: number; first: number }

/** Where every emoji and the headings lie in a list of this width. As many fit
 * on a line as the width has room for, and each has a square of this size. */
export function layOut(sections: readonly Section[], width: number, side: number) {
  const columns = Math.max(1, Math.floor(width / side));
  const wide = width / columns;
  const cells: Cell[] = [];
  let top = 0;
  const heads = sections.map((section): Head => {
    const { name, emoji, hint } = section;
    const head = { ...section, top, first: cells.length };
    if (name) top += HEAD;
    for (let index = 0; index < emoji.length; index++) {
      cells.push({ left: (index % columns) * wide, top: top + Math.floor(index / columns) * side, width: wide, height: side });
    }
    top += (Math.ceil(emoji.length / columns) || (hint ? 1 : 0)) * side;
    return head;
  });
  return { cells, heads, height: top };
}

/** The section at the top of what is on screen. The last ones are too short to
 * get there, so at the end of the list it is the last one. */
export function sectionAt(heads: readonly Head[], height: number, view: View) {
  if (view.top > 0 && view.top + view.height >= height - 1) return heads.length - 1;
  return heads.filter(({ top }) => top <= view.top + 1).length - 1;
}
