import { useEffect, useState } from 'react';

/** How long an interruption takes before anything on screen changes. */
export const MOMENT = 1_500;

/** Whether something has been so for a while. A short interruption is not worth
 * a word. */
export function useLasting(active: boolean, delay = MOMENT): boolean {
  const [lasting, setLasting] = useState(false);
  useEffect(() => {
    if (!active) return;
    const timer = window.setTimeout(() => setLasting(true), delay);
    return () => {
      window.clearTimeout(timer);
      setLasting(false);
    };
  }, [active, delay]);
  return active && lasting;
}

/** A value that can go missing for a moment. What was there last stays for that
 * long, so nothing flickers. */
export function useLinger<T>(value: T | undefined): T | undefined {
  const [last, setLast] = useState(value);
  if (value !== undefined && value !== last) setLast(value);
  const gone = useLasting(value === undefined);
  return value ?? (gone ? undefined : last);
}
