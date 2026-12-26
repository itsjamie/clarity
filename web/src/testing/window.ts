/**
 * jsdom answers no media queries and measures nothing. This answers the queries about size and
 * touch, tells of changes, and lets components watch sizes that never change.
 */
export function stubWindow({ width, height = 800, touch = false }: { width: number; height?: number; touch?: boolean }) {
  vi.stubGlobal('innerWidth', width);
  vi.stubGlobal('innerHeight', height);
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.stubGlobal('matchMedia', (query: string) => ({
    get matches() { return matches(query, touch); },
    addEventListener: (_: string, changed: () => void) => window.addEventListener('resize', changed),
    removeEventListener: (_: string, changed: () => void) => window.removeEventListener('resize', changed),
  }));
}

function matches(query: string, touch: boolean): boolean {
  if (query.includes(', ')) return query.split(', ').some((one) => matches(one, touch));
  if (query.includes(' and ')) return query.split(' and ').every((one) => matches(one, touch));
  const size = /^\((max|min)-(width|height): (\d+)px\)$/u.exec(query);
  if (size) {
    const shown = size[2] === 'width' ? window.innerWidth : window.innerHeight;
    return size[1] === 'max' ? shown <= Number(size[3]) : shown >= Number(size[3]);
  }
  if (query === '(pointer: coarse)') return touch;
  if (query === '(hover: hover)') return !touch;
  throw new Error(`No answer to ${query}`);
}
