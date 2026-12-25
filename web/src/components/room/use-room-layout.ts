import { useSyncExternalStore } from 'react';

import { usePhone, useWide } from '@/hooks/use-media';

import type { PanelPlace } from './room-panel-machine';

function onResize(changed: () => void): () => void {
  window.addEventListener('resize', changed);
  return () => window.removeEventListener('resize', changed);
}

/** Held upright. An on-screen keyboard takes much of the height, and must not turn this over. */
const isUpright = () => window.innerWidth < window.innerHeight * 1.5;

/** Where the panel goes while the room fills the page. */
export function usePagePlace(): PanelPlace {
  const wide = useWide();
  const phone = usePhone();
  const upright = useSyncExternalStore(onResize, isUpright);
  if (wide) return 'beside';
  return phone && upright ? 'below' : 'drawer';
}

/** Whether the window is at least this wide. */
export function useWindowFrom(width: number): boolean {
  return useSyncExternalStore(onResize, () => window.innerWidth >= width);
}
