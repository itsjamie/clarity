import type { ClockSample } from './session-deadline-machine';

/**
 * One watch per socket. Authentication starts listening. Valid frames
 * postpone a probe until 30 seconds of silence. Probing waits ten seconds
 * for the correlated reply, ignoring unrelated traffic. Lost is terminal
 * for this socket. The session may recover on a different socket.
 */
export type LinkWatch =
  | { kind: 'authenticating' }
  | { kind: 'listening'; since: ClockSample }
  | { kind: 'probing'; since: ClockSample; requestId: string }
  | { kind: 'lost' };

function elapsed(now: ClockSample, since: ClockSample): number {
  return Math.max(now.wall - since.wall, now.monotonic - since.monotonic);
}

export function checkWatch(watch: LinkWatch, now: ClockSample): 'wait' | 'probe' | 'lost' {
  switch (watch.kind) {
    case 'authenticating': return 'wait';
    case 'listening': return elapsed(now, watch.since) >= 30_000 ? 'probe' : 'wait';
    case 'probing': return elapsed(now, watch.since) >= 10_000 ? 'lost' : 'wait';
    case 'lost': return 'lost';
  }
}

export function advanceWatch(
  watch: LinkWatch,
  now: ClockSample,
  event:
    | { type: 'authenticated' }
    | { type: 'probe'; requestId: string }
    | { type: 'received'; replyTo: string | null },
): LinkWatch {
  const action = checkWatch(watch, now);
  if (action === 'lost') return { kind: 'lost' };
  if (event.type === 'probe') {
    return action === 'probe' ? { kind: 'probing', since: now, requestId: event.requestId } : watch;
  }
  if (watch.kind === 'authenticating' && event.type !== 'authenticated') return watch;
  if (watch.kind === 'probing' && (event.type !== 'received' || event.replyTo !== watch.requestId)) return watch;
  return { kind: 'listening', since: now };
}
