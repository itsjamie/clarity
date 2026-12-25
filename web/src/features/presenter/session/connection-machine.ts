import type { ErrorCode } from '@/generated/protocol';
import type { SignalingState } from '@/lib/signaling/signaling-client';

/** Why this page gave the room up: the server's code, or it stayed away too long, or the room is
 *  open in another tab now. */
export type RejectionReason = ErrorCode | 'lost' | 'replaced';

/**
 * The presenter's view of its room connection, which gates every control
 * that needs the server.
 *
 *   connecting   --SIGNALING(connected)-->     connected
 *   connected    --SIGNALING(anything else)--> reconnecting (since then)
 *   reconnecting --SIGNALING(connected)-->     connected
 *   any          --REJECTED(reason)-->         rejected   (the client stops retrying)
 *   rejected     --SIGNALING(connecting)-->    connecting (a fresh connect())
 *
 * Other signaling states leave the view where it is: before the first
 * authentication the room is still `connecting`, after it `reconnecting`.
 * Signaling only reports `connected` once authentication succeeded. From `since` on the server
 * waits for this page, and closes the room when that takes too long.
 */
export type PresenterConnection =
  | { kind: 'connecting' }
  | { kind: 'connected' }
  | { kind: 'reconnecting'; since: number }
  | { kind: 'rejected'; reason: RejectionReason };

export type PresenterConnectionEvent =
  | { type: 'SIGNALING'; state: SignalingState; now: number }
  | { type: 'REJECTED'; reason: RejectionReason };

export function connectionTransition(
  connection: PresenterConnection,
  event: PresenterConnectionEvent,
): PresenterConnection {
  if (event.type === 'REJECTED') return { kind: 'rejected', reason: event.reason };
  if (event.state === 'connected') {
    return connection.kind === 'connected' ? connection : { kind: 'connected' };
  }
  switch (connection.kind) {
    case 'connected':
      return { kind: 'reconnecting', since: event.now };
    case 'rejected':
      return event.state === 'connecting' ? { kind: 'connecting' } : connection;
    default:
      return connection;
  }
}
