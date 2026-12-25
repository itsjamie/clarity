import { useImperativeHandle, useState, type Ref } from 'react';

export type Say = (words: string) => void;

/**
 * Reads out what others see at a glance, through its `ref`. It has to be in the page before: a
 * screen reader hears only of changes. Every time counts as one, with the same words too.
 */
export function Said({ ref }: { ref: Ref<Say> }) {
  const [said, setSaid] = useState({ words: '', times: 0 });
  useImperativeHandle(ref, () => (words) => setSaid(({ times }) => ({ words, times: times + 1 })), []);
  return <p className="sr-only" role="status"><span key={said.times}>{said.words}</span></p>;
}
