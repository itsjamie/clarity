import { inviteCopyTransition as step } from './invite-copy-machine';

it('ignores stale writes and timers when copying another invite', () => {
  const request = Symbol();
  const pending = step({ kind: 'idle' }, { kind: 'start', request });
  expect(pending.kind).toBe('copying');
  const copied = step(pending, { kind: 'success', request });
  expect(copied.kind).toBe('copied');
  expect(step(copied, { kind: 'reset', request }).kind).toBe('idle');
  const fresh = Symbol();
  const retry = step(copied, { kind: 'start', request: fresh });
  expect(step(retry, { kind: 'reset', request })).toBe(retry);
  expect(step(retry, { kind: 'success', request })).toBe(retry);
  const manual = step(retry, { kind: 'blocked', request: fresh });
  expect(manual.kind).toBe('manual');
  expect(step(manual, { kind: 'success', request: fresh })).toBe(manual);
  expect(step(manual, { kind: 'reset', request: fresh }).kind).toBe('idle');
});
