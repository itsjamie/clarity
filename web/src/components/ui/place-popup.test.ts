import { placePopup, type Box, type Placement } from './place-popup';

const view: Box = { left: 0, top: 0, width: 400, height: 300 };
const panel = { width: 100, height: 80 };
const below: Placement = { side: 'bottom', align: 'start', gap: 4 };
const button = (left: number, top: number): Box => ({ left, top, width: 40, height: 30 });

describe('placePopup', () => {
  it('goes on the side it is asked to, with the edges it is asked to', () => {
    expect(placePopup(button(100, 100), panel, view, below))
      .toMatchObject({ side: 'bottom', left: 100, top: 134 });
    expect(placePopup(button(200, 100), panel, view, { ...below, align: 'end' }))
      .toMatchObject({ side: 'bottom', left: 140 });
    expect(placePopup(button(200, 100), panel, view, { ...below, side: 'top', align: 'center' }))
      .toMatchObject({ side: 'top', left: 170, top: 16 });
    expect(placePopup(button(100, 100), panel, view, { side: 'right', align: 'center', gap: 6 }))
      .toMatchObject({ side: 'right', left: 146, top: 75 });
    expect(placePopup(button(200, 100), panel, view, { side: 'left', align: 'start', gap: 6 }))
      .toMatchObject({ side: 'left', left: 94, top: 100 });
  });

  it('turns to the other side when only that has room', () => {
    expect(placePopup(button(100, 250), panel, view, below)).toMatchObject({ side: 'top', top: 166 });
    expect(placePopup(button(100, 10), panel, view, { ...below, side: 'top' }))
      .toMatchObject({ side: 'bottom', top: 44 });
    expect(placePopup(button(350, 100), panel, view, { side: 'right', align: 'start', gap: 4 }))
      .toMatchObject({ side: 'left', left: 246 });
  });

  it('goes below or above when it is too wide for both sides', () => {
    const wide = { width: 300, height: 80 };
    const beside: Placement = { side: 'left', align: 'start', gap: 6 };
    expect(placePopup(button(150, 100), wide, view, beside)).toMatchObject({ side: 'bottom', left: 92, top: 136 });
    expect(placePopup(button(150, 250), wide, view, { ...beside, side: 'right' })).toMatchObject({ side: 'top', top: 164 });
  });

  it('slides along the edge to stay in view', () => {
    expect(placePopup(button(360, 100), panel, view, below).left).toBe(292);
    expect(placePopup(button(0, 100), panel, view, { ...below, align: 'end' }).left).toBe(8);
  });

  it('takes the roomier side and scrolls when neither is tall enough', () => {
    const tall = { width: 100, height: 500 };
    expect(placePopup(button(100, 100), tall, view, below))
      .toMatchObject({ side: 'bottom', top: 134, maxHeight: 158 });
    expect(placePopup(button(100, 200), tall, view, below))
      .toMatchObject({ side: 'top', top: 8, maxHeight: 188 });
  });

  it('goes beside its anchor where it would be too low to use above and below, or over it', () => {
    const list = { width: 100, height: 250 };
    const useful: Placement = { ...below, least: 200 };
    expect(placePopup(button(200, 120), list, view, useful))
      .toMatchObject({ side: 'right', left: 244, top: 42, maxHeight: 284 });
    expect(placePopup(button(200, 120), list, view, { ...useful, side: 'top', align: 'end' }))
      .toMatchObject({ side: 'left', left: 96, top: 8 });
    // Low, but of use.
    expect(placePopup(button(200, 40), list, view, useful)).toMatchObject({ side: 'bottom', top: 74, maxHeight: 218 });
    expect(placePopup(button(200, 120), panel, view, useful)).toMatchObject({ side: 'bottom', top: 154 });
    const wide = { width: 300, height: 250 };
    expect(placePopup(button(200, 120), wide, view, useful)).toMatchObject({ side: 'left', left: 8, top: 42 });
    expect(placePopup(button(100, 120), wide, view, useful)).toMatchObject({ side: 'right', left: 92, top: 42 });
  });

  it('opens a context menu away from the pointer when it is near an edge', () => {
    const at = (left: number, top: number): Box => ({ left, top, width: 0, height: 0 });
    const context: Placement = { side: 'bottom', align: 'start', gap: 0 };
    expect(placePopup(at(50, 50), panel, view, context)).toMatchObject({ left: 50, top: 50 });
    expect(placePopup(at(390, 290), panel, view, context)).toMatchObject({ side: 'top', left: 290, top: 210 });
  });

  it('counts only what is visible while the page is zoomed or the keyboard is up', () => {
    const zoomed: Box = { left: 100, top: 60, width: 200, height: 120 };
    const spot = placePopup(button(110, 140), panel, zoomed, below);
    expect(spot).toMatchObject({ side: 'top', maxHeight: 68 });
    expect(placePopup(button(260, 100), panel, zoomed, below).left).toBe(192);
  });

  it('starts at the edge when the panel is wider than the view', () => {
    expect(placePopup(button(100, 100), { width: 600, height: 80 }, view, below).left).toBe(8);
  });
});
