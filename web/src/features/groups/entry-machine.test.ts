import { entryTransition, type Entry } from './entry-machine';

describe('form entry', () => {
  const typing: Entry = { kind: 'typing', round: 0 };
  const sent = entryTransition(typing, { kind: 'submit' });
  const settle = (busy: boolean, refused: boolean) => ({ kind: 'settle', busy, refused }) as const;

  it('clears only after an accepted request and keeps the text of a refused one', () => {
    expect(sent).toEqual({ kind: 'sent', round: 0 });
    expect(entryTransition(sent, { kind: 'submit' })).toBe(sent);
    expect(entryTransition(sent, settle(true, false))).toBe(sent);
    expect(entryTransition(sent, settle(false, true))).toEqual(typing);
    expect(entryTransition(sent, settle(false, false))).toEqual({ kind: 'typing', round: 1 });
  });

  it('ignores the outcome of other requests and clears at once when none is needed', () => {
    expect(entryTransition(typing, settle(false, false))).toBe(typing);
    expect(entryTransition(typing, { kind: 'finish' })).toEqual({ kind: 'typing', round: 1 });
  });
});
