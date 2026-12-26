/** Idle or failed can begin an explicit local test. Requesting becomes
 * measuring on the first level. Another microphone or other processing, which is
 * change, starts a running test over with its own ticket and takes back a failure.
 * Stop (including expiry or hiding the page) returns to idle. Denial, request
 * timeout or device loss ends in failed. Only the current attempt can update the
 * level or terminate the test. Leaving the page or the call disposes the entire
 * machine and its local input.
 */
export type MicTest =
  | { kind: 'idle' }
  | { kind: 'requesting'; ticket: symbol; constraints: MediaTrackConstraints }
  | { kind: 'measuring'; ticket: symbol; constraints: MediaTrackConstraints; level: number }
  | { kind: 'failed' };

export type MicTestEvent =
  | { kind: 'start' | 'change'; ticket: symbol; constraints: MediaTrackConstraints }
  | { kind: 'stop' | 'failed'; ticket: symbol }
  | { kind: 'level'; ticket: symbol; level: number };

export function micTestTransition(state: MicTest, event: MicTestEvent): MicTest {
  const running = 'ticket' in state;
  if (event.kind === 'start') return running ? state : { ...event, kind: 'requesting' };
  if (event.kind === 'change') return running ? { ...event, kind: 'requesting' } : state.kind === 'failed' ? { kind: 'idle' } : state;
  if (!running || state.ticket !== event.ticket) return state;
  switch (event.kind) {
    case 'stop': return { kind: 'idle' };
    case 'failed': return { kind: 'failed' };
    case 'level': return { ...state, kind: 'measuring', level: event.level };
  }
}
