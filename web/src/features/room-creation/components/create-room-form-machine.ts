/**
 * The create-room form's submission.
 *
 *   editing ──submit──▶ submitting ──created──▶ created
 *   editing ──selectionChanged──▶ editing (review who can join)
 *   submitting ──failed──▶ editing (with the error)
 *
 * Terminal: `created`. The form stays disabled while the app moves to the new
 * room, so one submission can only ever create one room.
 *
 * Each submission has an `AbortSignal`, which ends when the form goes away. An
 * answer that comes after that belongs to nobody: it sends no event, keeps no
 * credentials and opens no room.
 */
export type CreateRoomFormState =
  | { kind: 'editing'; error?: string }
  | { kind: 'submitting' }
  | { kind: 'created' };

export type CreateRoomFormEvent =
  | { type: 'selectionChanged' }
  | { type: 'submit' }
  | { type: 'created' }
  | { type: 'failed'; error: string };

export const EDITING_CREATE_ROOM_FORM: CreateRoomFormState = { kind: 'editing' };

/** The pure transition function; returns `state` itself when nothing changes. */
export function createRoomFormTransition(
  state: CreateRoomFormState,
  event: CreateRoomFormEvent,
): CreateRoomFormState {
  switch (event.type) {
    case 'selectionChanged':
      return state.kind === 'editing'
        ? { kind: 'editing', error: 'Your friends list changed. Review who can join and try again.' }
        : state;
    case 'submit':
      return state.kind === 'editing' ? { kind: 'submitting' } : state;
    case 'created':
      return state.kind === 'submitting' ? { kind: 'created' } : state;
    case 'failed':
      return state.kind === 'submitting' ? { kind: 'editing', error: event.error } : state;
  }
}
