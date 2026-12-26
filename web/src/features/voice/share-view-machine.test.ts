import { expect, it } from 'vitest';
import { viewing, type Viewing } from './share-view-machine';

it('bounds subscriptions, retires lost tracks and ignores late controls', () => {
  const watch = (state: Viewing, id: string) => viewing(state, { kind: 'watch', id, available: ['a','b','c','d','e'] });
  const empty: Viewing = { kind: 'empty' };
  expect(watch(empty,'old')).toBe(empty);
  const one = watch(empty,'a');
  expect(watch(one,'a')).toBe(one);
  const two = watch(one,'b');
  expect(two).toEqual({ kind: 'watching', ids: ['a','b'] });
  const four = watch(watch(two, 'c'), 'd');
  expect(four).toEqual({ kind: 'watching', ids: ['a','b','c','d'] });
  expect(watch(four,'e')).toBe(four);
  expect(watch(viewing(four, { kind: 'stop', id: 'b' }), 'e')).toEqual({ kind: 'watching', ids: ['a','c','d','e'] });
  expect(viewing(two,{ kind: 'stop', id: 'b' })).toEqual(one);
  expect(viewing(one,{ kind: 'stop', id: 'a' })).toEqual(empty);
  expect(viewing(two,{ kind: 'roster', available: ['a','c'] })).toEqual(one);
  expect(viewing(one,{ kind: 'roster', available: [] })).toEqual(empty);
  const closed = viewing(two,{ kind:'leave' });
  expect(closed.kind).toBe('closed');
  expect(watch(closed,'a')).toBe(closed);
});

it('puts a screen in the place of the one that makes room for it', () => {
  const available = ['a', 'b', 'c', 'd', 'e'];
  const swap = (state: Viewing, id: string, instead: string) => viewing(state, { kind: 'watch', id, instead, available });
  const two: Viewing = { kind: 'watching', ids: ['a', 'b'] };
  expect(swap(two, 'c', 'a')).toEqual({ kind: 'watching', ids: ['c', 'b'] });
  expect(swap(two, 'c', 'b')).toEqual({ kind: 'watching', ids: ['a', 'c'] });
  expect(swap(two, 'b', 'a')).toBe(two);
  expect(swap(two, 'gone', 'a')).toBe(two);
  // The other one ended while the question was open.
  expect(swap({ kind: 'watching', ids: ['b'] }, 'c', 'a')).toEqual({ kind: 'watching', ids: ['b', 'c'] });
  const four: Viewing = { kind: 'watching', ids: ['a','b','d','e'] };
  expect(swap(four, 'c', 'old')).toBe(four);
  expect(swap(four, 'c', 'd')).toEqual({ kind: 'watching', ids: ['a','b','c','e'] });
});
