import { describe, expect, it } from 'vitest';
import { outputRoute, transition, type Playback } from './voice-playback-machine';

const ticket = Symbol();
const routing: Playback = { kind: 'routing', ticket };
const starting = transition(routing, { kind: 'routed', ticket });
const playing = transition(starting, { kind: 'started', ticket });
const blocked = transition(starting, { kind: 'failed', ticket });

describe('audio playback transitions', () => {
  it('waits for the exact speaker and never substitutes an input or system default', () => {
    expect(outputRoute('', [])).toEqual({ kind: 'available', id: '' });
    expect(outputRoute('usb')).toEqual({ kind: 'available', id: 'usb' });
    expect(outputRoute('usb', [
      { deviceId: 'usb', kind: 'audioinput' }, { deviceId: 'default', kind: 'audiooutput' },
    ])).toEqual({ kind: 'missing', id: 'usb' });
    expect(outputRoute('usb', [{ deviceId: 'usb', kind: 'audiooutput' }]))
      .toEqual({ kind: 'available', id: 'usb' });
    const waiting = { kind: 'waiting' } as const;
    for (const kind of ['retry', 'paused', 'routed', 'started', 'failed'] as const) {
      expect(transition(waiting, { kind, ticket })).toBe(waiting);
    }
    expect(transition(waiting, { kind: 'detach' })).toEqual({ kind: 'detached' });
  });

  it('allows wake recovery only after successful playback', () => {
    expect(starting).toEqual({ kind: 'starting', ticket });
    expect(playing).toEqual({ kind: 'playing' });
    const wake = { kind: 'paused', ticket: Symbol() } as const;
    expect(transition(playing, wake)).toEqual({ kind: 'routing', ticket: wake.ticket });
    for (const state of [routing, starting, blocked]) expect(transition(state, wake)).toBe(state);
  });

  it('requires explicit retry after either failure and ignores stale completions', () => {
    expect(blocked).toEqual({ kind: 'blocked' });
    expect(transition(routing, { kind: 'failed', ticket })).toEqual(blocked);
    const retry = { kind: 'retry', ticket: Symbol() } as const;
    for (const state of [routing, starting, playing]) expect(transition(state, retry)).toBe(state);
    const next = transition(blocked, retry);
    expect(next).toEqual({ kind: 'routing', ticket: retry.ticket });
    expect(transition(next, { kind: 'routed', ticket })).toBe(next);
    const pending = transition(next, { kind: 'routed', ticket: retry.ticket });
    expect(transition(pending, { kind: 'started', ticket })).toBe(pending);
    expect(transition(pending, { kind: 'failed', ticket })).toBe(pending);
  });

  it('detaches permanently at every stage', () => {
    for (const state of [routing, starting, playing, blocked]) {
      const end = transition(state, { kind: 'detach' });
      expect(end).toEqual({ kind: 'detached' });
      for (const kind of ['retry', 'paused', 'routed', 'started', 'failed'] as const) {
        expect(transition(end, { kind, ticket })).toBe(end);
      }
    }
  });
});
