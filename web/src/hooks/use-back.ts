import { useCallback, useEffect } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { usePhone } from './use-media';

/** The router numbers the pages it opened in the browser history. */
const pageNumber = () => (window.history.state as { idx?: number } | null)?.idx ?? 0;

/** The pages in the browser history that were last seen in a wide window. */
const seenWide = new Set<number>();

/** Follows which pages those are, for `useBack`. */
export function useBackTrail() {
  const phone = usePhone();
  const { key } = useLocation();
  useEffect(() => {
    if (phone) seenWide.delete(pageNumber());
    else seenWide.add(pageNumber());
  }, [key, phone]);
}

/** Returns to where you were. Up is for a page with nothing of the app before
 * it, and for a window that became as narrow as a phone. While it was wide, the
 * list stood beside the page, so no step in the history leads to it. */
export function useBack(up: () => void) {
  const navigate = useNavigate();
  const phone = usePhone();
  return useCallback(() => {
    const before = pageNumber() - 1;
    if (before >= 0 && !(phone && seenWide.has(before))) void navigate(-1);
    else up();
  }, [navigate, phone, up]);
}
