/** Idle or failed can begin an explicit local test. Requesting becomes
 * measuring on the first level. Stop (including expiry or hiding the page)
 * returns to idle. Denial, request timeout or device loss ends in failed.
 * Only the current attempt can update the level or terminate the test.
 * Leaving the voice session disposes the entire machine and its local input.
 */
export type MicTest =
  | { kind: 'idle' }
  | { kind: 'requesting'; ticket: symbol; constraints: MediaTrackConstraints }
  | { kind: 'measuring'; ticket: symbol; constraints: MediaTrackConstraints; level: number }
  | { kind: 'failed' };

export type MicTestEvent =
  | { kind: 'start'; ticket: symbol; constraints: MediaTrackConstraints }
  | { kind: 'stop' | 'failed'; ticket: symbol }
  | { kind: 'level'; ticket: symbol; level: number };

export function micTestTransition(state: MicTest, event: MicTestEvent): MicTest {
  if (event.kind === 'start') {
    return 'ticket' in state ? state : { ...event, kind: 'requesting' };
  }
  if (!('ticket' in state) || state.ticket !== event.ticket) return state;
  switch (event.kind) {
    case 'stop': return { kind: 'idle' };
    case 'failed': return { kind: 'failed' };
    case 'level': return { ...state, kind: 'measuring', level: event.level };
  }
}
