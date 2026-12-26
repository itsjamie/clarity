/** What asked for an ICE restart. */
export type RestartSource = 'failure' | 'viewer' | 'manual';

/**
 * Recovery of one viewer's media connection. Each peer has its own, so
 * recovering one viewer never touches another.
 *
 *   healthy    --RESTART-->                  restarting(1)    arm-grace, offer-ice-restart
 *   restarting --RESTART-->                  restarting       (coalesced: one restart in flight)
 *   restarting --OFFER_UNSENT-->             stalled          cancel-grace
 *   restarting --CONNECTED | ANSWERED(connected)--> healthy  cancel-grace
 *   restarting --GRACE_ELAPSED(failed)-->    rebuilding       rebuild
 *   restarting --GRACE_ELAPSED(not failed)--> healthy
 *   stalled    --SIGNALING_RESTORED | RESTART--> restarting(n+1)  arm-grace, offer-ice-restart
 *   healthy    --SIGNALING_RESTORED(failed)--> restarting(1)  arm-grace, offer-ice-restart
 *   rebuilding --CONNECTED-->                healthy          cancel-grace
 *   rebuilding --RESTART(failure)-->         restarting(1)    arm-grace, offer-ice-restart
 *   rebuilding --GRACE_ELAPSED-->            healthy          (stops claiming recovery)
 *   any        --CLOSED-->                   rebuilding       cancel-grace, rebuild
 *
 * `rebuilding` is the state a rebuilt connection starts in: the `rebuild`
 * effect discards the failed connection and creates a fresh one.
 *
 * `CLOSED` means that the browser itself closed the connection, which Chrome
 * does to every one of them when the computer goes to sleep. Nothing revives a
 * closed connection, so no restart is tried.
 *
 * Invariants: at most one ICE-restart offer is outstanding per peer, so an
 * answer always belongs to the latest offer; `stalled` never has a timer and
 * only signaling coming back (or a manual retry) moves it on.
 */
export type PeerRecovery =
  | { kind: 'healthy' }
  | { kind: 'restarting'; attempt: number }
  | { kind: 'stalled'; attempt: number }
  | { kind: 'rebuilding' };

export type PeerRecoveryEvent =
  | { type: 'RESTART'; source: RestartSource }
  | { type: 'OFFER_UNSENT' }
  | { type: 'ANSWERED'; connected: boolean }
  | { type: 'CONNECTED' }
  | { type: 'GRACE_ELAPSED'; failed: boolean }
  | { type: 'SIGNALING_RESTORED'; failed: boolean }
  | { type: 'CLOSED' };

export type PeerRecoveryEffect = 'offer-ice-restart' | 'arm-grace' | 'cancel-grace' | 'rebuild';

export interface PeerRecoveryTransition {
  state: PeerRecovery;
  effects: readonly PeerRecoveryEffect[];
}

/** How long an ICE restart may take before the connection is rebuilt. */
export const RECOVERY_GRACE_MS = 8_000;

export function recoveryTransition(
  state: PeerRecovery,
  event: PeerRecoveryEvent,
): PeerRecoveryTransition {
  switch (event.type) {
    case 'RESTART':
      if (state.kind === 'healthy') return restart(1);
      if (state.kind === 'stalled') return restart(state.attempt + 1);
      if (state.kind === 'rebuilding' && event.source === 'failure') return restart(1);
      return unchanged(state);
    case 'OFFER_UNSENT':
      return state.kind === 'restarting'
        ? { state: { kind: 'stalled', attempt: state.attempt }, effects: ['cancel-grace'] }
        : unchanged(state);
    case 'ANSWERED':
      return state.kind === 'restarting' && event.connected ? recovered() : unchanged(state);
    case 'CONNECTED':
      return state.kind === 'restarting' || state.kind === 'rebuilding'
        ? recovered()
        : unchanged(state);
    case 'GRACE_ELAPSED':
      if (state.kind === 'restarting') {
        return event.failed
          ? { state: { kind: 'rebuilding' }, effects: ['rebuild'] }
          : { state: { kind: 'healthy' }, effects: [] };
      }
      return state.kind === 'rebuilding'
        ? { state: { kind: 'healthy' }, effects: [] }
        : unchanged(state);
    case 'SIGNALING_RESTORED':
      if (state.kind === 'stalled') return restart(state.attempt + 1);
      return state.kind === 'healthy' && event.failed ? restart(1) : unchanged(state);
    case 'CLOSED':
      return { state: { kind: 'rebuilding' }, effects: ['cancel-grace', 'rebuild'] };
  }
}

/** Whether a recovery is under way, so a manual restart would be coalesced. */
export function isRecovering(state: PeerRecovery): boolean {
  return state.kind !== 'healthy';
}

function restart(attempt: number): PeerRecoveryTransition {
  // The timer is armed first so an offer that cannot be sent (OFFER_UNSENT,
  // which cancels it) leaves no timer behind.
  return { state: { kind: 'restarting', attempt }, effects: ['arm-grace', 'offer-ice-restart'] };
}

function recovered(): PeerRecoveryTransition {
  return { state: { kind: 'healthy' }, effects: ['cancel-grace'] };
}

function unchanged(state: PeerRecovery): PeerRecoveryTransition {
  return { state, effects: [] };
}
