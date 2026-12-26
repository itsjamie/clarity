/** Idle, done and failed can open review for the current public key.
 * Cancel returns to idle. Only confirmation for that key starts saving.
 * The matching completion reports done or failed. No terminal state.
 * Never sign a second request while the replacement is being saved. */
export type Replacement =
  | { kind: 'idle' | 'failed' | 'done' }
  | { kind: 'review'; key: string }
  | { kind: 'saving'; ticket: symbol };

type Event =
  | { kind: 'review'; key: string }
  | { kind: 'cancel' }
  | { kind: 'confirm'; key: string; ticket: symbol }
  | { kind: 'done' | 'failed'; ticket: symbol };

export function replaceTransition(state: Replacement, event: Event): Replacement {
  switch (event.kind) {
    case 'review':
      return state.kind === 'saving' || state.kind === 'review' ? state : event;
    case 'cancel':
      return state.kind === 'review' ? { kind: 'idle' } : state;
    case 'confirm':
      return state.kind === 'review' && state.key === event.key
        ? { kind: 'saving', ticket: event.ticket } : state;
    default:
      return state.kind === 'saving' && state.ticket === event.ticket ? { kind: event.kind } : state;
  }
}
