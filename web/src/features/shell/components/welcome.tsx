import type { ReactNode } from 'react';
import { useStepFocus } from '@/hooks/use-step-focus';
import coast from '../../../../../crates/clarity-desktop/assets/coast.svg';

/** What Clarity is, above the first run and on the page for guests. */
export function Welcome() {
  return (
    <header className="welcome">
      <img src={coast} width={360} height={172} alt="" />
      <h1 tabIndex={-1}>Clarity Share</h1>
      <p>A private place to talk, call and share your screen with friends.</p>
    </header>
  );
}

/** The one card of a page without the app around it: what this is, and a step
 * below. */
export function StartCard({ children }: { children: ReactNode }) {
  return <main className="first-run"><div className="first-run__card"><Welcome />{children}</div></main>;
}

/** What a step is about, and what to know about it. */
export function StepTitle({ id, title, children }: { id?: string; title: string; children: ReactNode }) {
  const heading = useStepFocus();
  return <div className="first-run__who"><h2 ref={heading} id={id} tabIndex={-1}>{title}</h2><p>{children}</p></div>;
}
