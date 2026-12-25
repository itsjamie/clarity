import type { ReplyTarget } from '@/generated/protocol';
import { PIECE } from '@/lib/media/bars';

/** The most pieces of a voice message: ten minutes. */
export const MOST = 10 * 60_000 / PIECE;
/** Nobody says anything in less than half a second. So the second Enter of
 * someone who presses twice in the menu does not send it. */
const LEAST = 500 / PIECE;

/** Why a recording ended that nobody stopped: there is no room for more, the
 * microphone is gone, the red dot is, or something else plays. */
export type Cut = 'full' | 'lost' | 'left' | 'played';

/**
 * One voice message while someone records it.
 * - `opening` waits for the microphone, and maybe for an answer to the browser.
 * - `recording` has an open microphone. Every 100 ms add a level, so their
 *   number is also the time.
 * - `ending` lets the last words in. After that the microphone closes and the
 *   file is made. With `send` it goes out then, and answers that message.
 * - `over` has nothing left to hear. It is the only terminal state.
 * The red dot shows in the two states that can have an open microphone, and in
 * no other. Stop while opening is over at once, because there is nothing to
 * keep. Send counts after half a second, also while it ends. Ten minutes end
 * it, as does a cut. Each recording has a state of its own, so nothing late can
 * reach the next one.
 */
export type Recording =
  | { kind: 'opening' }
  | { kind: 'recording'; levels: readonly number[] }
  | { kind: 'ending'; levels: readonly number[]; cut?: Cut; send?: { replyTo?: ReplyTarget } }
  | { kind: 'over' };

export type RecordingEvent =
  | { kind: 'opened' }
  /** So many pieces there are by now. One that comes late stands for those before it too. */
  | { kind: 'heard'; pieces: number; level: number }
  | { kind: 'stop'; cut?: Cut }
  | { kind: 'send'; replyTo?: ReplyTarget }
  | { kind: 'over' };

export function canSend(state: Recording): state is Extract<Recording, { levels: readonly number[] }> {
  return 'levels' in state && state.levels.length >= LEAST;
}

export function recordingTransition(state: Recording, event: RecordingEvent): Recording {
  switch (event.kind) {
    case 'opened': return state.kind === 'opening' ? { kind: 'recording', levels: [] } : state;
    case 'heard': {
      if (!('levels' in state)) return state;
      const more = Math.min(event.pieces, MOST) - state.levels.length;
      if (more <= 0) return state;
      const next = { ...state, levels: [...state.levels, ...Array<number>(more).fill(event.level)] };
      return next.kind === 'recording' && next.levels.length === MOST ? { ...next, kind: 'ending', cut: 'full' } : next;
    }
    case 'stop':
      if (state.kind === 'opening') return { kind: 'over' };
      return state.kind === 'recording' ? { ...state, kind: 'ending', ...(event.cut && { cut: event.cut }) } : state;
    case 'send': return canSend(state) ? { ...state, kind: 'ending', send: { replyTo: event.replyTo } } : state;
    case 'over': return state.kind === 'over' ? state : { kind: 'over' };
  }
}
