import {
  isRecovering,
  recoveryTransition,
  type PeerRecovery,
  type PeerRecoveryEvent,
} from './peer-recovery-machine';

describe('peer recovery machine', () => {
  it.each(['failure', 'viewer', 'manual'] as const)('restarts a healthy peer on a %s request', (source) => {
    const next = recoveryTransition({ kind: 'healthy' }, { type: 'RESTART', source });
    expect(next.state).toEqual({ kind: 'restarting', attempt: 1 });
    expect(next.effects).toEqual(['arm-grace', 'offer-ice-restart']);
  });

  it('absorbs restart requests while a restart is in flight', () => {
    const restarting: PeerRecovery = { kind: 'restarting', attempt: 1 };
    for (const source of ['failure', 'viewer', 'manual'] as const) {
      const next = recoveryTransition(restarting, { type: 'RESTART', source });
      expect(next.state).toBe(restarting);
      expect(next.effects).toEqual([]);
    }
  });

  it('recovers when the connection comes back', () => {
    const restarting: PeerRecovery = { kind: 'restarting', attempt: 2 };
    expect(recoveryTransition(restarting, { type: 'CONNECTED' }))
      .toEqual({ state: { kind: 'healthy' }, effects: ['cancel-grace'] });
    expect(recoveryTransition(restarting, { type: 'ANSWERED', connected: true }))
      .toEqual({ state: { kind: 'healthy' }, effects: ['cancel-grace'] });
    expect(recoveryTransition(restarting, { type: 'ANSWERED', connected: false }).state).toBe(restarting);
  });

  it('rebuilds a connection still failed when the grace window ends', () => {
    expect(recoveryTransition({ kind: 'restarting', attempt: 1 }, { type: 'GRACE_ELAPSED', failed: true }))
      .toEqual({ state: { kind: 'rebuilding' }, effects: ['rebuild'] });
    expect(recoveryTransition({ kind: 'restarting', attempt: 1 }, { type: 'GRACE_ELAPSED', failed: false }))
      .toEqual({ state: { kind: 'healthy' }, effects: [] });
  });

  it('stalls without a timer when the restart cannot be signaled', () => {
    const stalled = recoveryTransition({ kind: 'restarting', attempt: 1 }, { type: 'OFFER_UNSENT' });
    expect(stalled).toEqual({ state: { kind: 'stalled', attempt: 1 }, effects: ['cancel-grace'] });
    expect(recoveryTransition(stalled.state, { type: 'GRACE_ELAPSED', failed: true }).state).toBe(stalled.state);
  });

  it('resumes a stalled restart when signaling is back', () => {
    const resumed = recoveryTransition({ kind: 'stalled', attempt: 1 }, { type: 'SIGNALING_RESTORED', failed: true });
    expect(resumed).toEqual({
      state: { kind: 'restarting', attempt: 2 },
      effects: ['arm-grace', 'offer-ice-restart'],
    });
  });

  it('restarts a peer that failed while signaling was down', () => {
    expect(recoveryTransition({ kind: 'healthy' }, { type: 'SIGNALING_RESTORED', failed: true }).state)
      .toEqual({ kind: 'restarting', attempt: 1 });
    const healthy: PeerRecovery = { kind: 'healthy' };
    expect(recoveryTransition(healthy, { type: 'SIGNALING_RESTORED', failed: false }).state).toBe(healthy);
  });

  it('settles a rebuilt connection', () => {
    const rebuilding: PeerRecovery = { kind: 'rebuilding' };
    expect(recoveryTransition(rebuilding, { type: 'CONNECTED' }).state).toEqual({ kind: 'healthy' });
    expect(recoveryTransition(rebuilding, { type: 'RESTART', source: 'viewer' }).state).toBe(rebuilding);
    expect(recoveryTransition(rebuilding, { type: 'RESTART', source: 'failure' }).state)
      .toEqual({ kind: 'restarting', attempt: 1 });
    expect(recoveryTransition(rebuilding, { type: 'GRACE_ELAPSED', failed: false }).state)
      .toEqual({ kind: 'healthy' });
  });

  it.each<PeerRecovery>([
    { kind: 'healthy' },
    { kind: 'restarting', attempt: 1 },
    { kind: 'stalled', attempt: 2 },
    { kind: 'rebuilding' },
  ])('rebuilds a connection the browser closed while $kind', (state) => {
    expect(recoveryTransition(state, { type: 'CLOSED' }))
      .toEqual({ state: { kind: 'rebuilding' }, effects: ['cancel-grace', 'rebuild'] });
  });

  it('ignores events that do not apply to a healthy peer', () => {
    const healthy: PeerRecovery = { kind: 'healthy' };
    const events: PeerRecoveryEvent[] = [
      { type: 'OFFER_UNSENT' },
      { type: 'ANSWERED', connected: true },
      { type: 'CONNECTED' },
      { type: 'GRACE_ELAPSED', failed: true },
    ];
    for (const event of events) expect(recoveryTransition(healthy, event).state).toBe(healthy);
    expect(isRecovering(healthy)).toBe(false);
    expect(isRecovering({ kind: 'stalled', attempt: 1 })).toBe(true);
  });
});
