import { expect, it } from 'vitest';
import { mediaTransition, type MediaState } from './media-machine';

const step = mediaTransition<string, number>;
const ticket = Symbol();
const late = Symbol();
const idle: MediaState<string, number> = { kind: 'idle' };
const loading = step(idle, { kind: 'start', ticket });
const active = step(loading, { kind: 'mount', ticket, engine: 'a', snapshot: 0 });

it('mounts and updates only the engine that was started', () => {
  expect(loading).toEqual({ kind: 'loading', ticket });
  expect(step(idle, { kind: 'mount', ticket, engine: 'a', snapshot: 0 })).toBe(idle);
  expect(step(loading, { kind: 'mount', ticket: late, engine: 'a', snapshot: 0 })).toBe(loading);
  expect(step(loading, { kind: 'update', engine: 'a', snapshot: 1 })).toBe(loading);
  expect(active).toEqual({ kind: 'active', ticket, current: { engine: 'a', snapshot: 0 } });
  expect(step(active, { kind: 'mount', ticket, engine: 'b', snapshot: 0 })).toBe(active);
  expect(step(active, { kind: 'update', engine: 'b', snapshot: 1 })).toBe(active);
  expect(step(active, { kind: 'update', engine: 'a', snapshot: 1 })).toMatchObject({ current: { engine: 'a', snapshot: 1 } });
});

it('retires the engine on stop or a new start', () => {
  for (const state of [loading, active]) {
    expect(step(state, { kind: 'stop' })).toEqual(idle);
    const next = step(state, { kind: 'start', ticket: late });
    expect(next).toEqual({ kind: 'loading', ticket: late });
    expect(step(next, { kind: 'update', engine: 'a', snapshot: 1 })).toBe(next);
  }
  expect(step(idle, { kind: 'stop' })).toBe(idle);
});
