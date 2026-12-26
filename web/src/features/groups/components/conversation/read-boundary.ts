/** The layout viewport can extend under a keyboard or beyond a zoomed
 * screen. Only hit-test the marker when its center is on screen and
 * its full height is visible. All coordinates are in layout CSS pixels. */
export function readPoint(
  rect: Pick<DOMRect, 'left' | 'width' | 'top' | 'height'>,
  viewport: Pick<VisualViewport, 'offsetLeft' | 'offsetTop' | 'width' | 'height'>,
) {
  const x = rect.left + rect.width / 2;
  if (rect.width <= 0 || rect.height <= 0 ||
      x < viewport.offsetLeft || x >= viewport.offsetLeft + viewport.width ||
      rect.top < viewport.offsetTop || rect.top + rect.height > viewport.offsetTop + viewport.height) {
    return;
  }
  return { x, y: rect.top + rect.height / 2 };
}
