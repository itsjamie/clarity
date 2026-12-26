import { replaceTransition } from './replace-identity-machine';

it('requires a review for the current identity and ignores stale completions', () => {
  const idle = { kind: 'idle' } as const;
  const review = { kind: 'review', key: 'first' } as const;
  const confirm = { kind: 'confirm', key: 'first', ticket: Symbol() } as const;
  expect(replaceTransition(idle, confirm)).toBe(idle);
  expect(replaceTransition(idle, review)).toEqual(review);
  expect(replaceTransition(review, { kind: 'cancel' })).toEqual(idle);
  expect(replaceTransition(review, { ...confirm, key: 'changed' })).toBe(review);
  const saving = replaceTransition(review, confirm);
  expect(saving).toEqual({ kind: 'saving', ticket: confirm.ticket });
  expect(replaceTransition(saving, review)).toBe(saving);
  expect(replaceTransition(saving, confirm)).toBe(saving);
  expect(replaceTransition(saving, { kind: 'cancel' })).toBe(saving);
  for (const kind of ['failed', 'done'] as const) {
    expect(replaceTransition(saving, { kind, ticket: Symbol() })).toBe(saving);
    const result = replaceTransition(saving, { kind, ticket: confirm.ticket });
    expect(result).toEqual({ kind });
    expect(replaceTransition(result, review)).toEqual(review);
  }
});
