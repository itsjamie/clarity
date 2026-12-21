import { expect, it } from 'vitest';
import { viewing, type Viewing } from './share-view-machine';

it('bounds subscriptions, retires lost tracks and ignores late controls', () => {
  const watch = (state: Viewing, id: string) => viewing(state, { kind: 'watch', id, available: ['a','b','c'] });
  const empty: Viewing = { kind: 'empty' };
  expect(watch(empty,'old')).toBe(empty);
  const one = watch(empty,'a');
  expect(watch(one,'a')).toBe(one);
  const two = watch(one,'b');
  expect(two).toEqual({ kind: 'watching', ids: ['a','b'] });
  expect(watch(two,'c')).toBe(two);
  expect(viewing(two,{ kind: 'stop', id: 'b' })).toEqual(one);
  expect(viewing(one,{ kind: 'stop', id: 'a' })).toEqual(empty);
  expect(viewing(two,{ kind: 'roster', available: ['a','c'] })).toEqual(one);
  expect(viewing(one,{ kind: 'roster', available: [] })).toEqual(empty);
  const closed = viewing(two,{ kind:'leave' });
  expect(closed.kind).toBe('closed');
  expect(watch(closed,'a')).toBe(closed);
});
