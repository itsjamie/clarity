import { useLayoutEffect, useState, type RefObject } from 'react';
import { whenSlow } from './when-slow';

/** What is this close to the screen gets ready for it. */
const NEAR = 400;

/** How close an element is to what shows of the list that it scrolls with. In
 * a list that flies past, everything new is still far. `list` selects it. */
export function useOnScreen(element: RefObject<Element | null>, list: string): 'far' | 'near' | 'seen' {
  const [near, setNear] = useState(false);
  const [seen, setSeen] = useState(false);
  useLayoutEffect(() => {
    const node = element.current!;
    const root = node.closest(list)!;
    const watch = (tell: (reached: boolean) => void, margin: number) => {
      const observer = new IntersectionObserver(entries => tell(entries.at(-1)!.isIntersecting), { root, rootMargin: margin + 'px 0px' });
      observer.observe(node);
      return observer;
    };
    let callOff: (() => void) | undefined;
    const observers = [watch(reached => {
      callOff?.();
      if (reached) callOff = whenSlow(() => setNear(true));
      else setNear(false);
    }, NEAR), watch(setSeen, 0)];
    // They answer after the first frame. A list at its end stays there, so the
    // answer is known before, and what is ready does not blink.
    if (root.scrollHeight - root.scrollTop - root.clientHeight < 1) {
      const above = root.getBoundingClientRect().top - node.getBoundingClientRect().bottom;
      setNear(above < NEAR);
      setSeen(above < 0);
    }
    return () => {
      callOff?.();
      observers.forEach(observer => observer.disconnect());
    };
  }, [element, list]);
  return !near ? 'far' : seen ? 'seen' : 'near';
}
