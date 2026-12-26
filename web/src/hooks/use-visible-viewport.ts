import { useLayoutEffect } from 'react';

/** Tells the stylesheet how much of the page an on-screen keyboard leaves in
 * view. Some keyboards resize only the visual viewport. Browser zoom does too,
 * and stays with the browser. */
export function useVisibleViewport(): void {
  useLayoutEffect(() => {
    const viewport = window.visualViewport;
    if (!viewport) return;
    const style = document.documentElement.style;
    const clear = () => {
      style.removeProperty('--visible-height');
      style.removeProperty('--visible-top');
    };
    const fit = () => {
      if (viewport.scale !== 1 || viewport.height >= window.innerHeight || viewport.height <= 0) return clear();
      style.setProperty('--visible-height', viewport.height + 'px');
      style.setProperty('--visible-top', viewport.offsetTop + 'px');
    };
    fit();
    viewport.addEventListener('resize', fit);
    viewport.addEventListener('scroll', fit);
    window.addEventListener('resize', fit);
    return () => {
      viewport.removeEventListener('resize', fit);
      viewport.removeEventListener('scroll', fit);
      window.removeEventListener('resize', fit);
      clear();
    };
  }, []);
}
