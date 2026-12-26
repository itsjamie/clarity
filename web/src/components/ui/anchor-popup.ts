import { placePopup, type Box, type Placement } from './place-popup';
import type { Point } from './popup-machine';
import { stayOnTop } from './stay-on-top';

/**
 * Shows `panel` on the top layer beside `anchor`, or at a `point` inside it, and keeps it there
 * until the returned cleanup runs. The top layer is above every scroll container, dialog and
 * fullscreen element, so nothing clips the panel and it needs no z-index. `onLost` runs when the
 * anchor leaves the page or is scrolled out of sight.
 */
export function anchorPopup(
  panel: HTMLElement,
  anchor: Element,
  point: Point | null,
  placement: Placement,
  onLost: () => void,
): () => void {
  const place = () => {
    // The height the panel wants, even while it is shorter and scrolls.
    const height = parseFloat(panel.style.height) || panel.scrollHeight + panel.offsetHeight - panel.clientHeight;
    const size = { width: panel.offsetWidth, height };
    const spot = placePopup(boxOf(anchor, point), size, visibleArea(), placement);
    panel.dataset.side = spot.side;
    panel.style.left = `${Math.round(spot.left)}px`;
    panel.style.top = `${Math.round(spot.top)}px`;
    panel.style.maxHeight = `${Math.floor(spot.maxHeight)}px`;
  };
  const follow = (event: Event) => {
    if (event.target instanceof Node && panel.contains(event.target)) return;
    if (anchor.isConnected) place();
    else onLost();
  };
  let frame = 0;
  // The page draws itself for the new size only after it hears of it, and that can move the anchor.
  const resized = (event: Event) => {
    follow(event);
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => follow(event));
  };
  const release = raisePopup(panel, place);
  place();

  const view = window.visualViewport;
  window.addEventListener('scroll', follow, { capture: true, passive: true });
  window.addEventListener('resize', resized);
  view?.addEventListener('resize', resized);
  view?.addEventListener('scroll', follow);
  // jsdom has neither observer.
  const sizes = typeof ResizeObserver === 'function' ? new ResizeObserver(place) : null;
  sizes?.observe(panel);
  sizes?.observe(anchor);
  const sight = typeof IntersectionObserver === 'function'
    ? new IntersectionObserver((entries) => { if (!entries.at(-1)!.isIntersecting) onLost(); })
    : null;
  sight?.observe(anchor);

  return () => {
    cancelAnimationFrame(frame);
    window.removeEventListener('scroll', follow, { capture: true });
    window.removeEventListener('resize', resized);
    view?.removeEventListener('resize', resized);
    view?.removeEventListener('scroll', follow);
    sizes?.disconnect();
    sight?.disconnect();
    release();
    // It can go on without an anchor, where its style sheet puts it.
    for (const property of ['left', 'top', 'max-height']) panel.style.removeProperty(property);
    delete panel.dataset.side;
  };
}

/** Shows `panel` on the top layer, where its style sheet or `place` puts it, until the returned
 * cleanup runs. */
export function raisePopup(panel: HTMLElement, place?: () => void): () => void {
  panel.showPopover?.();
  // Older browsers have no top layer. The panel then lies in the page, where moving does no harm.
  const release = 'showPopover' in panel
    ? stayOnTop(panel, () => {
      panel.showPopover();
      place?.();
    })
    : null;
  return () => {
    release?.();
    if (panel.isConnected) panel.hidePopover?.();
  };
}

function boxOf(anchor: Element, point: Point | null): Box {
  const box = anchor.getBoundingClientRect();
  return point ? { left: box.left + point.x, top: box.top + point.y, width: 0, height: 0 } : box;
}

/** The part of the page a person can see: not under the on-screen keyboard, not zoomed away. */
function visibleArea(): Box {
  const view = window.visualViewport;
  if (!view) return { left: 0, top: 0, width: window.innerWidth, height: window.innerHeight };
  return { left: view.offsetLeft, top: view.offsetTop, width: view.width, height: view.height };
}
