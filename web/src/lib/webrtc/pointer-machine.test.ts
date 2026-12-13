import { expect, it } from 'vitest';
import { transitionPointer } from './pointer-machine';

it('bounds strokes and separates names and gestures', () => {
  const point = (now: number, name = 'Sam') => ({
    kind: 'point', now, marker: { kind: 'marker', name, x: now, y: 0 },
  } as const);
  let state = transitionPointer({ kind: 'enabled' }, point(0));
  for (let i = 1; i <= 40; i++) state = transitionPointer(state, point(i * 80));
  expect(state.kind === 'visible' && state.trail.length).toBe(32);
  state = transitionPointer(state, point(3280, 'Lee'));
  expect(state.kind === 'visible' && state.trail.length).toBe(1);
  state = transitionPointer(state, point(3600, 'Lee'));
  expect(state.kind === 'visible' && state.trail.length).toBe(1);
});

it('blocks disabled and rapid points and fences stale expiry by marker identity', () => {
  const marker = {kind: 'marker', name: 'Sam', x: 0, y: 65535} as const;
  const point = {kind: 'point', marker, now: 0} as const;
  const disabled = transitionPointer({kind: 'enabled'}, {kind: 'toggle'});
  expect(transitionPointer(disabled, point)).toBe(disabled);
  const ready = transitionPointer(disabled, {kind: 'toggle'});
  const first = transitionPointer(ready, point);
  expect(first.kind).toBe('visible');
  expect(transitionPointer(first, point)).toBe(first);
  const next = transitionPointer(first, {...point, now: 300, marker: {...marker}});
  expect(transitionPointer(next, {kind: 'expire', marker})).toBe(next);
  expect(transitionPointer(first, {kind: 'expire', marker})).toEqual(ready);
  expect(transitionPointer(next, {kind: 'clear'})).toEqual(ready);
});
