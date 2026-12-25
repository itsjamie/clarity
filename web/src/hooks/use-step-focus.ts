import { useLayoutEffect, useRef } from 'react';

/** For the title of a step that takes the place of another one, such as the
 * answer to a question. The button that led here is gone, so the keyboard and a
 * screen reader go on from the title. A field of the step keeps the focus, and
 * so does whatever else somebody went to in the meantime. There is no moment in
 * which the step is there and the focus is not. */
export function useStepFocus() {
  const heading = useRef<HTMLHeadingElement>(null);
  useLayoutEffect(() => {
    const at = document.activeElement;
    if (at === document.body || at instanceof HTMLHeadingElement) heading.current?.focus();
  }, []);
  return heading;
}
