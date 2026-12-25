export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

export type Side = 'top' | 'bottom' | 'left' | 'right';
export type Align = 'start' | 'center' | 'end';

export interface Placement {
  /** The side of the anchor to try first. */
  side: Side;
  /** Which edges line up along that side. */
  align: Align;
  /** Pixels between the anchor and the panel. */
  gap: number;
  /** The height that a panel above or below its anchor needs to be of use. */
  least?: number;
}

interface Spot {
  side: Side;
  left: number;
  top: number;
  maxHeight: number;
}

const OPPOSITE: Record<Side, Side> = { top: 'bottom', bottom: 'top', left: 'right', right: 'left' };
const MARGIN = 8;

/**
 * Where a panel goes beside its anchor. It takes the preferred side, or the other one when only
 * that has room or has more of it. A panel too wide for the left and the right goes below or above
 * instead. One that would be too low there goes to the left or the right, and over its anchor where
 * a window is narrow too. Then it slides along the edge until it is inside `view`. A panel taller
 * than the room it gets is told to scroll. A panel at a point grows away from the pointer, like a
 * system context menu, instead of sliding under it.
 */
export function placePopup(
  anchor: Box,
  panel: { width: number; height: number },
  view: Box,
  { side: asked, align, gap, least = 0 }: Placement,
): Spot {
  const near = { left: view.left + MARGIN, top: view.top + MARGIN };
  const far = { left: view.left + view.width - MARGIN, top: view.top + view.height - MARGIN };
  const end = { left: anchor.left + anchor.width, top: anchor.top + anchor.height };
  const room: Record<Side, number> = {
    top: anchor.top - gap - near.top,
    bottom: far.top - gap - end.top,
    left: anchor.left - gap - near.left,
    right: far.left - gap - end.left,
  };
  const isStacked = (side: Side) => side === 'top' || side === 'bottom';
  const narrow = !isStacked(asked) && panel.width > Math.max(room.left, room.right);
  const low = isStacked(asked) && Math.min(panel.height, least) > Math.max(room.top, room.bottom);
  const side = narrow ? 'bottom' : low ? (align === 'start' ? 'right' : 'left') : asked;
  const stacked = isStacked(side);
  const needed = stacked ? panel.height : panel.width;
  const chosen = needed <= room[side] || room[side] >= room[OPPOSITE[side]] ? side : OPPOSITE[side];

  const maxHeight = Math.max(0, stacked ? room[chosen] : far.top - near.top);
  const height = Math.min(panel.height, maxHeight);
  const slide = (axis: 'left' | 'top', size: number) => {
    const from = anchor[axis];
    const to = end[axis];
    const spot = { start: from, center: (from + to - size) / 2, end: to - size }[align];
    if (from === to && spot + size > far[axis]) return Math.max(near[axis], from - size);
    return Math.max(near[axis], Math.min(spot, far[axis] - size));
  };

  if (stacked) {
    const top = chosen === 'bottom' ? end.top + gap : anchor.top - gap - height;
    return { side: chosen, left: slide('left', panel.width), top, maxHeight };
  }
  const left = chosen === 'right' ? Math.min(end.left + gap, far.left - panel.width) : anchor.left - gap - panel.width;
  return { side: chosen, left: Math.max(near.left, left), top: slide('top', height), maxHeight };
}
