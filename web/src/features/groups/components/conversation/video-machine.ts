/**
 * A video in a conversation. Only its still loads by itself.
 * - `still` waits for a press.
 * - `loading` fetches the whole file, and nobody else can end it than its
 *   ticket.
 * - `open` has the file and plays it. The player says how that goes.
 * - `foreign` has it as well, but this browser cannot play it. So it can only
 *   be saved.
 * - `failed` says why there is no file, and waits for another press.
 * A file may have 50 MB. So one video has its file at a time, and `leave` gives
 * it back: somebody canceled, or another one was pressed. What comes for a
 * ticket from before changes nothing. No terminal state.
 */
export type VideoState =
  | { kind: 'still' }
  | { kind: 'loading'; ticket: symbol }
  | { kind: 'open' | 'foreign'; file: Blob }
  | { kind: 'failed'; error: string };

export type VideoEvent =
  | { kind: 'press'; ticket: symbol }
  | { kind: 'loaded'; ticket: symbol; file: Blob }
  | { kind: 'failed'; ticket: symbol; error: string }
  | { kind: 'foreign' | 'leave' };

export function videoTransition(state: VideoState, event: VideoEvent): VideoState {
  switch (event.kind) {
    case 'press': return state.kind === 'still' || state.kind === 'failed' ? { kind: 'loading', ticket: event.ticket } : state;
    case 'loaded': return state.kind === 'loading' && state.ticket === event.ticket ? { kind: 'open', file: event.file } : state;
    case 'failed': return state.kind === 'loading' && state.ticket === event.ticket ? { kind: 'failed', error: event.error } : state;
    case 'foreign': return state.kind === 'open' ? { kind: 'foreign', file: state.file } : state;
    case 'leave': return state.kind === 'failed' ? state : { kind: 'still' };
  }
}
