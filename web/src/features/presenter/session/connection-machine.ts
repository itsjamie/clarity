import type { SignalingState } from '@/lib/signaling/signaling-client';

/**
 * The presenter's view of its room connection, which gates every control
 * that needs the server.
 *
 *   connecting   --SIGNALING(connected)-->     connected
 *   connected    --SIGNALING(anything else)--> reconnecting
 *   reconnecting --SIGNALING(connected)-->     connected
 *   any          --AUTH_FAILED(message)-->     rejected   (the client stops retrying)
 *   rejected     --SIGNALING(connecting)-->    connecting (a fresh connect())
 *
 * Other signaling states leave the view where it is: before the first
 * authentication the room is still `connecting`, after it `reconnecting`.
 * Signaling only reports `connected` once authentication succeeded.
 */
export type PresenterConnection =
  | { kind: 'connecting' }
  | { kind: 'connected' }
  | { kind: 'reconnecting' }
  | { kind: 'rejected'; message: string };

export type PresenterConnectionEvent =
  | { type: 'SIGNALING'; state: SignalingState }
  | { type: 'AUTH_FAILED'; message: string };

export function connectionTransition(
  connection: PresenterConnection,
  event: PresenterConnectionEvent,
): PresenterConnection {
  if (event.type === 'AUTH_FAILED') return { kind: 'rejected', message: event.message };
  if (event.state === 'connected') {
    return connection.kind === 'connected' ? connection : { kind: 'connected' };
  }
  switch (connection.kind) {
    case 'connected':
      return { kind: 'reconnecting' };
    case 'rejected':
      return event.state === 'connecting' ? { kind: 'connecting' } : connection;
    default:
      return connection;
  }
}
