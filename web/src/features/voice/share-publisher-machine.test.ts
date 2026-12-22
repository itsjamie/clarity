import { describe, expect, it } from 'vitest';
import { transition as step, type ShareState } from './share-publisher-machine';

describe('share publisher machine', () => {
  const ticket = Symbol();
  const next = Symbol();
  const start = { kind: 'start', ticket } as const;
  const requesting = step({ kind: 'idle' }, start);
  const live = step(requesting, { kind: 'published', ticket });
  const switching = step(live, { kind: 'start', ticket: next });
  const paused = step(live, { kind: 'pause' });

  it('publishes once and pauses both sources until resumed', () => {
    expect(requesting).toEqual({ kind: 'requesting', ticket });
    expect(step(requesting, start)).toBe(requesting);
    expect(live).toMatchObject({ kind: 'live', ticket });
    expect(paused).toMatchObject({ kind: 'paused', ticket });
    expect(step(paused, start)).toBe(paused);
    expect(step(paused, { kind: 'resume' })).toEqual(live);
  });

  it('keeps the source on picker cancellation and retires it on selection', () => {
    expect(switching).toMatchObject({ kind: 'switching', ticket, next });
    expect(step(switching, { kind: 'selected', ticket })).toBe(switching);
    expect(step(switching, { kind: 'failed', ticket: next, error: 'cancel' }))
      .toEqual({ kind: 'live', ticket, error: 'cancel' });
    const replacement = step(switching, { kind: 'selected', ticket: next });
    expect(replacement).toEqual({ kind: 'requesting', ticket: next });
    expect(step(replacement, { kind: 'published', ticket })).toBe(replacement);
    expect(step(replacement, { kind: 'ended', ticket })).toBe(replacement);
    expect(step(replacement, { kind: 'failed', ticket, error: 'late' })).toBe(replacement);
  });

  it('keeps the open picker when the original ends or fails while switching', () => {
    for (const event of [{ kind: 'ended', ticket }, { kind: 'failed', ticket, error: 'lost' }] as const) {
      const state = step(switching, event);
      expect(state).toEqual({ kind: 'requesting', ticket: next });
      expect(step(state, { kind: 'selected', ticket: next })).toBe(state);
      expect(step(state, { kind: 'published', ticket: next })).toMatchObject({ kind: 'live', ticket: next });
      expect(step(state, { kind: 'failed', ticket: next, error: 'cancel' })).toEqual({ kind: 'failed', error: 'cancel' });
    }
    expect(step(switching, { kind: 'stop' })).toEqual({ kind: 'idle' });
    expect(step(switching, { kind: 'dispose' }).kind).toBe('disposed');
  });

  it('allows retries after failure, stop and capture loss, but never disposal', () => {
    for (const state of [requesting, live, paused]) {
      const failed: ShareState = step(state, { kind: 'failed', ticket, error: 'lost' });
      expect(failed).toEqual({ kind: 'failed', error: 'lost' });
      expect(step(failed, start)).toEqual(requesting);
      expect(step(state, { kind: 'ended', ticket })).toEqual({ kind: 'idle' });
      expect(step(state, { kind: 'stop' })).toEqual({ kind: 'idle' });
      const disposed = step(state, { kind: 'dispose' });
      expect(disposed.kind).toBe('disposed');
      expect(step(disposed, start)).toBe(disposed);
    }
  });
});
