import type { ReactNode } from 'react';

/** What did not work with a message, in the place where it did not, and the
 * buttons that go on from there. */
export function Trouble({ text, children }: { text?: string | false; children: ReactNode }) {
  return <div className="message__trouble actions">{text && <span role="alert">{text}</span>}{children}</div>;
}
