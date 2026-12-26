import type { SignalingState } from '@/lib/signaling/signaling-client';
import { connectionTransition, type PresenterConnection } from './connection-machine';

describe('presenter connection machine', () => {
  it('connects once signaling authenticates', () => {
    const connection = signal({ kind: 'connecting' }, 'connecting', 'authenticating');
    expect(connection).toEqual({ kind: 'connecting' });
    expect(signal(connection, 'connected')).toEqual({ kind: 'connected' });
  });

  it('reconnects, rather than connects again, after signaling drops', () => {
    for (const state of ['reconnecting', 'connecting', 'authenticating', 'failed', 'closed'] as const) {
      expect(signal({ kind: 'connected' }, state)).toEqual({ kind: 'reconnecting', since: 1 });
    }
    // The first loss counts, however long the way back takes.
    const reconnecting = signal({ kind: 'connected' }, 'reconnecting', 'connecting', 'authenticating');
    expect(reconnecting).toEqual({ kind: 'reconnecting', since: 1 });
    expect(signal(reconnecting, 'connected')).toEqual({ kind: 'connected' });
  });

  it('stays rejected after a definitive refusal until it connects afresh', () => {
    const rejected = connectionTransition(
      signal({ kind: 'connecting' }, 'failed'),
      { type: 'REJECTED', reason: 'authentication_failed' },
    );
    expect(rejected).toEqual({ kind: 'rejected', reason: 'authentication_failed' });
    expect(signal(rejected, 'closed', 'failed')).toBe(rejected);
    expect(signal(rejected, 'connecting')).toEqual({ kind: 'connecting' });
  });
});

function signal(connection: PresenterConnection, ...states: SignalingState[]): PresenterConnection {
  return states.reduce(
    (current, state, index) => connectionTransition(current, { type: 'SIGNALING', state, now: index + 1 }),
    connection,
  );
}
