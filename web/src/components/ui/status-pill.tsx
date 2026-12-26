import type { ReactNode } from 'react';

interface StatusPillProps {
  /** `live` is the filled green of the LIVE pill, the only label in capitals. */
  tone?: 'neutral' | 'live' | 'success' | 'warning' | 'danger' | 'accent';
  children: ReactNode;
}

/** A word of state beside a name, such as "LIVE" or "Request". */
export function StatusPill({ tone = 'neutral', children }: StatusPillProps) {
  return <span className={`ui-pill ui-pill--${tone}`}>{children}</span>;
}
