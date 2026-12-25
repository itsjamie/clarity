import { useSyncExternalStore } from 'react';
import { touchFirst } from './use-media';

/** A phone has no windows, so what is visible there is in front. */
const inFront = () => document.visibilityState === 'visible' && (touchFirst() || document.hasFocus());

function subscribe(changed: () => void) {
  window.addEventListener('focus', changed);
  window.addEventListener('blur', changed);
  document.addEventListener('visibilitychange', changed);
  return () => {
    window.removeEventListener('focus', changed);
    window.removeEventListener('blur', changed);
    document.removeEventListener('visibilitychange', changed);
  };
}

/** Whether this window has someone's attention. */
export const useInFront = () => useSyncExternalStore(subscribe, inFront);
