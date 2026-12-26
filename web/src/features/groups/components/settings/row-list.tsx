import { useId, type ReactNode } from 'react';
import { keepFocusInRows } from '@/hooks/row-focus';

/** `NavRow`s of one kind, such as channels, under a heading of their own if they
 * need one. When a row goes away, the keyboard moves on to the next. */
export function RowList({ title, note, search, children }: {
  title?: string; note?: ReactNode;
  /** A field that finds some of the rows. */
  search?: ReactNode;
  children: ReactNode;
}) {
  const id = useId();
  const rows = <div className="row-card row-list" ref={keepFocusInRows}>{children}</div>;
  if (!title && !search) return rows;
  return (
    <section className="settings-block" aria-labelledby={title && id}>
      {title && <h2 id={id}>{title}</h2>}
      {note && <p className="quiet">{note}</p>}
      {search}
      {rows}
    </section>
  );
}
