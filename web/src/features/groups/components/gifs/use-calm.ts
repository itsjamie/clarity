import { useSyncExternalStore } from 'react';
import { savesData, useLessMotion } from '@/hooks/use-media';
import { loadAppSettings } from '@/lib/settings/app-settings';

/** The settings are a page of their own, so they change only in another tab
 * while there is a GIF here. */
function otherTabs(changed: () => void) {
  window.addEventListener('storage', changed);
  return () => window.removeEventListener('storage', changed);
}

/** Whether GIFs wait for a press: the system asks for less motion, the browser
 * for less data, or the settings say so. */
export function useCalm(): boolean {
  const less = useLessMotion();
  const plays = useSyncExternalStore(otherTabs, () => loadAppSettings().playGifs);
  return less || savesData() || !plays;
}
