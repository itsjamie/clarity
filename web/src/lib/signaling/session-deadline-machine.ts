export interface ClockSample {
  wall: number;
  monotonic: number;
}

export type DeadlineReason = 'expired' | 'lost';
export type DeadlineEvent =
  | { type: 'authenticated' | 'snapshot'; seconds: number }
  | { type: 'lost' | 'check' };

/**
 * A new session starts connecting with a one-minute budget. Authentication
 * starts the room clock. A lost socket enters recovery for at most one minute,
 * without extending room life. Only successful authentication clears recovery.
 * Snapshots can shorten the room deadline. A check or late event crossing
 * either deadline ends the session permanently.
 */
export type SessionDeadline =
  | { kind: 'connecting'; until: ClockSample }
  | { kind: 'active'; expiry: ClockSample }
  | { kind: 'recovering'; expiry: ClockSample; until: ClockSample }
  | { kind: 'ended'; reason: DeadlineReason };

function after(now: ClockSample, seconds: number): ClockSample {
  return { wall: now.wall + seconds * 1000, monotonic: now.monotonic + seconds * 1000 };
}

export function beginSession(now: ClockSample): SessionDeadline {
  return { kind: 'connecting', until: after(now, 60) };
}

// The wall clock can include sleep on platforms where performance.now freezes.
// The monotonic clock prevents a backwards wall clock change extending a share.
function remaining(end: ClockSample, now: ClockSample): number {
  return Math.min(end.wall - now.wall, end.monotonic - now.monotonic);
}

export function nextCheck(state: SessionDeadline, now: ClockSample): number {
  if (state.kind === 'ended') return 0;
  return Math.min(
    'expiry' in state ? remaining(state.expiry, now) : Infinity,
    'until' in state ? remaining(state.until, now) : Infinity,
  );
}

export function advanceDeadline(
  state: SessionDeadline,
  event: DeadlineEvent,
  now: ClockSample,
): SessionDeadline {
  if (state.kind === 'ended') return state;
  if ('expiry' in state && remaining(state.expiry, now) <= 0) return { kind: 'ended', reason: 'expired' };
  if ('until' in state && remaining(state.until, now) <= 0) return { kind: 'ended', reason: 'lost' };
  if (event.type === 'lost' && state.kind === 'active') {
    return { ...state, kind: 'recovering', until: after(now, 60) };
  }
  if (!('seconds' in event)) return state;
  if (state.kind === 'connecting' && event.type !== 'authenticated') return state;
  if (event.seconds <= 0) return { kind: 'ended', reason: 'expired' };
  const proposed = after(now, event.seconds);
  const expiry = 'expiry' in state ? {
    wall: Math.min(state.expiry.wall, proposed.wall),
    monotonic: Math.min(state.expiry.monotonic, proposed.monotonic),
  } : proposed;
  return state.kind === 'recovering' && event.type === 'snapshot'
    ? { ...state, expiry }
    : { kind: 'active', expiry };
}
