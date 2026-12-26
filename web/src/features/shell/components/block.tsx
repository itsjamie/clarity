import type { ReactNode } from 'react';

/** Rows of one kind under a small heading, on Home and Friends. */
export function Block({ title, label = title, children }: { title: string; label?: string; children: ReactNode }) {
  return <section className="home-block" aria-label={label}><h2>{title}</h2><div className="row-card">{children}</div></section>;
}

/** Who someone is, in the quiet line below their name. Two people can choose
 * the same name, and only the code tells them apart. */
export function Known({ by, code }: { by?: string; code?: string }) {
  return <>{by && <bdi>{by}</bdi>}{by && code && ' '}{code && <span className="known-code">{code}</span>}</>;
}
