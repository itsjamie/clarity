import { useEffect, useRef, useState, type FocusEvent } from 'react';

/** Lets a row stay in its list while it is in use. In another list it would be
 * a new row, without the menu, the card or the question that opened from it.
 * Spread `hold` on what holds all of that, and tell it where the row is now.
 * Without a `code`, `held` is only where the last one was. */
export function useHeldRow<Held extends { code?: string }>(first: Held) {
  const [held, keep] = useState(first);
  const holder = useRef<Element>(null);
  const { code } = held;
  useEffect(() => {
    if (code === undefined) return;
    // After what a mouse opened, the focus is back on the row, but nobody sees
    // or needs it there once the mouse is elsewhere.
    const elsewhere = ({ target }: PointerEvent) => {
      const row = holder.current!;
      if (row.contains(target as Node) || row.querySelector('[aria-expanded="true"]') || document.activeElement?.matches(':focus-visible')) return;
      keep(last => ({ ...last, code: undefined }));
    };
    document.addEventListener('pointerover', elsewhere);
    return () => document.removeEventListener('pointerover', elsewhere);
  }, [code]);
  const hold = (row: Held) => ({
    onFocus: ({ currentTarget }: FocusEvent) => {
      holder.current = currentTarget;
      keep(now => now.code === row.code ? now : row);
    },
    onBlur: ({ currentTarget, relatedTarget }: FocusEvent) => {
      // A window that loses the focus keeps its place, and a press on the words
      // of a question leads nowhere else.
      if (currentTarget.contains(relatedTarget ?? document.activeElement) || currentTarget.querySelector('dialog')) return;
      keep(last => ({ ...last, code: undefined }));
    },
  });
  return { held, hold };
}
