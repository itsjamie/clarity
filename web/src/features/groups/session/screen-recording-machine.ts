import type { Conversation } from './channel-machine';
import type { Choice, MediaFacts } from './file-machine';

/** A recording that nobody else has yet. */
export type Film = Choice & { media: MediaFacts };

/** The microphone before a recording. Its ticket tells one opening from another. */
export type Microphone = { kind: 'off' } | { kind: 'opening' | 'on'; ticket: symbol };

/**
 * One recording of the screen for the whole tab, from the question before it to
 * the look at it. It belongs to the conversation where it was asked for.
 * - `none` is nothing, and where it ends.
 * - `asking` has the question open. The microphone is off until someone turns it
 *   on there, and it opens at once, so that the browser asks for it before the
 *   screen. `problem` says why the last try came to nothing.
 * - `choosing` waits for the picker of the browser.
 * - `recording` has the screen since `since`. The bar is on every page.
 * - `finishing` makes a file of it. Nothing is open anymore.
 * - `look` shows it to the one who made it. It goes nowhere before they say so.
 *   One that waits in the message box can come back here.
 * Recording again begins at the question, with the `last` one at hand until a
 * new one has begun. Before that every way back leads to the look at it. A
 * picker that someone closes is a way back too. A screen that did not come, or
 * a microphone that is gone, is a problem to read in the question. The nonce is
 * new with each picker, and stays with what comes of it. What a former one
 * still brings changes nothing. Forget ends everything at any time.
 */
export type ScreenRecording =
  | { kind: 'none' }
  | { kind: 'asking'; at: Conversation; microphone: Microphone; problem?: string; last?: Film }
  | { kind: 'choosing'; at: Conversation; microphone: Microphone; nonce: string; last?: Film }
  | { kind: 'recording' | 'finishing'; at: Conversation; microphone: boolean; nonce: string; since: number }
  | { kind: 'look'; at: Conversation; film: Film };

export type ScreenRecordingEvent =
  | { kind: 'ask'; at: Conversation }
  | { kind: 'again' | 'leave' | 'forget' }
  /** Turned on with a ticket, and off without one. */
  | { kind: 'microphone'; ticket?: symbol }
  | { kind: 'opened'; ticket: symbol }
  /** It did not open, or it is gone. */
  | { kind: 'refused'; ticket: symbol; problem: string }
  | { kind: 'choose' | 'dismissed' | 'stop'; nonce: string }
  | { kind: 'failed'; nonce: string; problem: string }
  | { kind: 'begun'; nonce: string; now: number }
  | { kind: 'finished'; film: Film }
  /** Shows one again that waits in the message box. */
  | { kind: 'show'; at: Conversation; film: Film };

export const nothing: ScreenRecording = { kind: 'none' };
const off: Microphone = { kind: 'off' };

export function screenRecordingTransition(state: ScreenRecording, event: ScreenRecordingEvent): ScreenRecording {
  switch (event.kind) {
    case 'forget': return state.kind === 'none' ? state : nothing;
    case 'ask': return state.kind === 'none' ? { kind: 'asking', at: event.at, microphone: off } : state;
    case 'show': return state.kind === 'none' ? { kind: 'look', at: event.at, film: event.film } : state;
    case 'again': return state.kind === 'look' ? { kind: 'asking', at: state.at, microphone: off, last: state.film } : state;
    case 'leave':
      if (state.kind === 'look') return nothing;
      return state.kind === 'asking' || state.kind === 'choosing' ? back(state) : state;
    case 'microphone':
      return state.kind === 'asking' ? question(state, event.ticket ? { kind: 'opening', ticket: event.ticket } : off) : state;
    case 'opened': case 'refused': {
      if ((state.kind !== 'asking' && state.kind !== 'choosing') || state.microphone.kind === 'off' || state.microphone.ticket !== event.ticket) return state;
      return event.kind === 'opened' ? { ...state, microphone: { kind: 'on', ticket: event.ticket } } : question(state, off, event.problem);
    }
    case 'choose': {
      if (state.kind !== 'asking' || state.microphone.kind === 'opening') return state;
      const { at, microphone, last } = state;
      return { kind: 'choosing', at, microphone, nonce: event.nonce, ...(last && { last }) };
    }
    case 'dismissed': return state.kind === 'choosing' && state.nonce === event.nonce ? back(state) : state;
    case 'begun': {
      if (state.kind !== 'choosing' || state.nonce !== event.nonce) return state;
      const { at, microphone, nonce } = state;
      return { kind: 'recording', at, microphone: microphone.kind === 'on', nonce, since: event.now };
    }
    case 'stop': return state.kind === 'recording' && state.nonce === event.nonce ? { ...state, kind: 'finishing' } : state;
    case 'failed':
      if (state.kind === 'choosing' && state.nonce === event.nonce) return question(state, state.microphone, event.problem);
      return state.kind === 'finishing' && state.nonce === event.nonce ? question(state, off, event.problem) : state;
    case 'finished': return state.kind === 'finishing' && state.nonce === event.film.nonce ? { kind: 'look', at: state.at, film: event.film } : state;
  }
}

function question({ at, last }: { at: Conversation; last?: Film }, microphone: Microphone, problem?: string): ScreenRecording {
  return { kind: 'asking', at, microphone, ...(problem && { problem }), ...(last && { last }) };
}

function back({ at, last }: { at: Conversation; last?: Film }): ScreenRecording {
  return last ? { kind: 'look', at, film: last } : nothing;
}

/** What belongs to a state: open devices, and a place for the recording in the
 * draft of its conversation. Everything else is closed and given back. */
export function holds(state: ScreenRecording): { screen: boolean; microphone: boolean; place?: { at: Conversation; nonce: string } } {
  switch (state.kind) {
    case 'none': return { screen: false, microphone: false };
    case 'asking': case 'choosing': {
      const { at, last, microphone } = state;
      return { screen: false, microphone: microphone.kind !== 'off', ...(last && { place: { at, nonce: last.nonce } }) };
    }
    case 'recording': case 'finishing': {
      const { at, nonce } = state;
      const open = state.kind === 'recording';
      return { screen: open, microphone: open && state.microphone, place: { at, nonce } };
    }
    case 'look': return { screen: false, microphone: false, place: { at: state.at, nonce: state.film.nonce } };
  }
}
