import { useCallback, useSyncExternalStore } from 'react';

/** A phone, also on its side, shows one level at a time. Keep it in step with
 * the style sheets. */
const PHONE = '(max-width: 759px), (max-width: 1023px) and (max-height: 499px) and (pointer: coarse)';
/** From here on a side panel fits beside the content. */
const WIDE = '(min-width: 1200px)';
const TOUCH = '(pointer: coarse)';

function useMedia(query: string): boolean {
  const subscribe = useCallback((changed: () => void) => {
    const media = window.matchMedia(query);
    media.addEventListener('change', changed);
    return () => media.removeEventListener('change', changed);
  }, [query]);
  return useSyncExternalStore(subscribe, () => window.matchMedia(query).matches);
}

export const usePhone = () => useMedia(PHONE);
export const useWide = () => useMedia(WIDE);
/** Whether to draw for fingers. */
export const useTouch = () => useMedia(TOUCH);
/** Someone asked the system for less motion. */
export const useLessMotion = () => useMedia('(prefers-reduced-motion: reduce)');

/** An on-screen keyboard needs its Return key for line breaks, and focus in a
 * field would open it. Ask at the time of the event. */
export function touchFirst(): boolean {
  return window.matchMedia(TOUCH).matches;
}

/** Someone asked the browser to load less. Not every browser tells. */
export function savesData(): boolean {
  return !!(navigator as { connection?: { saveData?: boolean } }).connection?.saveData;
}
