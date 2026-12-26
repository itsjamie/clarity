/** Pixels in a millisecond. Nobody can look at what goes by faster. */
const FAST = 2;
/** A list that has not moved for this long has stopped. */
const STOPPED_MS = 100;

let last: { list?: EventTarget | null; top: number; at: number } = { top: 0, at: 0 };
/** The timer that ends a flight, or nothing while no list flies. */
let landing: number | undefined;
const waiting = new Set<() => void>();

function land() {
  window.clearTimeout(landing);
  landing = undefined;
  for (const start of waiting) start();
  waiting.clear();
}

// Only this way a list below hears it, because scrolling does not bubble.
window.addEventListener('scroll', ({ target }) => {
  if (!(target instanceof Element)) return;
  const before = last, at = performance.now();
  last = { list: target, top: target.scrollTop, at };
  const time = at - before.at;
  // A single leap is no flight. It leads to something that someone wants to see.
  if (before.list === target && time < STOPPED_MS && Math.abs(last.top - before.top) > FAST * time) {
    window.clearTimeout(landing);
    landing = window.setTimeout(land, STOPPED_MS);
  } else if (landing !== undefined) land();
}, { capture: true, passive: true });

/** Runs something now, or once the list that someone sends flying is slow enough
 * to look at. What only goes by gets no work. Returns how to call it off. */
export function whenSlow(start: () => void): () => void {
  if (landing === undefined) start();
  else waiting.add(start);
  return () => { waiting.delete(start); };
}
