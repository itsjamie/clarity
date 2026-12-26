/** The test of the speakers. Idle or failed starts one, which plays until its own
 * sound ended or failed. Other speakers take back a failure, and let a sound that
 * plays come to its end. Only the ticket of the sound that plays can end it.
 */
export type SoundTest =
  | { kind: 'idle' }
  | { kind: 'playing'; ticket: symbol; output: string }
  | { kind: 'failed' };

export type SoundTestEvent =
  | { kind: 'start'; ticket: symbol; output: string }
  | { kind: 'change' }
  | { kind: 'ended' | 'failed'; ticket: symbol };

export function soundTestTransition(state: SoundTest, event: SoundTestEvent): SoundTest {
  switch (event.kind) {
    case 'start': return state.kind === 'playing' ? state : { ...event, kind: 'playing' };
    case 'change': return state.kind === 'failed' ? { kind: 'idle' } : state;
    case 'ended':
    case 'failed': return state.kind === 'playing' && state.ticket === event.ticket
      ? { kind: event.kind === 'ended' ? 'idle' : 'failed' } : state;
  }
}
