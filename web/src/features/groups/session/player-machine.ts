import type { Conversation } from './channel-machine';
import type { MediaInfo } from './file-machine';

/** A voice message to listen to, under the ID of its message. The server has its
 * file, or it is a recording that nobody sent yet. */
export interface Clip {
  id: string;
  milliseconds: number;
  from: { at: Conversation; media: MediaInfo } | Blob;
}

/**
 * What plays voice messages, one at a time, for the whole tab.
 * - `idle` has nothing.
 * - `loading` fetches the file, and begins at `at` once it is there. Its ticket
 *   tells it from an earlier try.
 * - `playing` and `paused` have the file. `at` is the place in it, in
 *   milliseconds.
 * - `foreign` has it too, but this browser cannot play it. So it can only be
 *   saved.
 * - `failed` says why nothing is heard, and a press tries again.
 * A press on another clip takes the place of this one, and so does a seek,
 * which begins there. On the same one a press pauses, goes on, or gives up
 * loading, and a seek moves it. At its end a clip pauses at its start and keeps
 * its file, so it can play again at once. From there a seek begins too, as if
 * nobody had heard it yet. Hold and resume come from a headset, the keyboard or
 * the browser. Yield makes room for another sound, so it also gives up loading.
 * Silent means that there is no way to the speakers. Stop forgets all of it. No
 * terminal state.
 */
export type Player =
  | { kind: 'idle' }
  | { kind: 'loading'; clip: Clip; at: number; ticket: symbol }
  | { kind: 'playing' | 'paused'; clip: Clip; at: number; file: Blob }
  | { kind: 'foreign'; clip: Clip; file: Blob }
  | { kind: 'failed'; clip: Clip; error: string };

export type PlayerEvent =
  | { kind: 'press'; clip: Clip; ticket: symbol }
  | { kind: 'seek'; clip: Clip; at: number; ticket: symbol }
  | { kind: 'loaded'; ticket: symbol; file: Blob }
  | { kind: 'failed'; ticket: symbol; error: string }
  | { kind: 'silent'; error: string }
  | { kind: 'time'; at: number }
  | { kind: 'hold' | 'yield' | 'resume' | 'ended' | 'foreign' | 'stop' };

export const idle: Player = { kind: 'idle' };

export function playerTransition(state: Player, event: PlayerEvent): Player {
  switch (event.kind) {
    case 'press': case 'seek': {
      const { clip, ticket } = event;
      const at = event.kind === 'seek' ? Math.max(0, Math.min(clip.milliseconds, event.at)) : 0;
      if (state.kind === 'idle' || state.kind === 'failed' || state.clip.id !== clip.id) {
        return clip.from instanceof Blob ? { kind: 'playing', clip, at, file: clip.from } : { kind: 'loading', clip, at, ticket };
      }
      if (state.kind === 'foreign') return state;
      if (event.kind === 'seek') return state.kind === 'paused' && !state.at ? { ...state, kind: 'playing', at } : { ...state, at };
      return state.kind === 'loading' ? idle : { ...state, kind: state.kind === 'playing' ? 'paused' : 'playing' };
    }
    case 'loaded': return state.kind === 'loading' && state.ticket === event.ticket ? { kind: 'playing', clip: state.clip, at: state.at, file: event.file } : state;
    case 'failed': return state.kind === 'loading' && state.ticket === event.ticket ? { kind: 'failed', clip: state.clip, error: event.error } : state;
    case 'stop': return state.kind === 'idle' ? state : idle;
    case 'yield': if (state.kind === 'loading') return idle;
  }
  if (state.kind !== 'playing' && state.kind !== 'paused') return state;
  switch (event.kind) {
    case 'time': return state.kind === 'playing' ? { ...state, at: Math.min(state.clip.milliseconds, event.at) } : state;
    case 'hold': case 'yield': return state.kind === 'playing' ? { ...state, kind: 'paused' } : state;
    case 'resume': return state.kind === 'paused' ? { ...state, kind: 'playing' } : state;
    case 'ended': return { ...state, kind: 'paused', at: 0 };
    case 'silent': return { kind: 'failed', clip: state.clip, error: event.error };
    case 'foreign': return { kind: 'foreign', clip: state.clip, file: state.file };
  }
}
