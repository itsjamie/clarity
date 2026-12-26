import type { Wish } from './channel-machine';
import type { Outcome } from './command-outcome';

/** What did not work, and why. */
interface Failure { wishes: readonly Wish[]; outcome: Exclude<Outcome, { kind: 'done' }> }

/**
 * What someone did with the reactions of one message, until the server has it.
 * Still has nothing to do. A press starts sending. What is pressed during that
 * waits behind it in order, each emoji once. Pressing one that waits again takes
 * it out, because the server never heard of it. Where everyone has a single
 * reaction, only the last press waits.
 * When the server confirms the one on its way, the next goes out, except for
 * what was confirmed just now. So quick presses end where the last one says.
 * A refusal that is only about that one emoji does not stop the others. It is
 * remembered, and when all are through, it ends in failed. Any other outcome
 * ends there at once and takes back all that was not confirmed.
 * Retry sends that again. Clear and another press forget it.
 * Only the outcome with the ticket of the one on its way counts. No terminal
 * state.
 */
export type ReactionState =
  | { kind: 'still' }
  | { kind: 'sending'; ticket: symbol; sent: Wish; waiting: readonly Wish[]; refused?: Failure }
  | ({ kind: 'failed' } & Failure);

/** Every ticket is for the command that the event may start. */
export type ReactionEvent =
  | { kind: 'press'; ticket: symbol; wish: Wish; single: boolean }
  | { kind: 'settle'; ticket: symbol; outcome: Outcome; next: symbol }
  | { kind: 'retry'; ticket: symbol }
  | { kind: 'clear' };

const still = { kind: 'still' } as const;

export function reactionTransition(state: ReactionState, event: ReactionEvent): ReactionState {
  switch (event.kind) {
    case 'press': {
      const { ticket, wish, single } = event;
      if (state.kind !== 'sending') return { kind: 'sending', ticket, sent: wish, waiting: [] };
      if (single) return { ...state, waiting: [wish] };
      const same = state.waiting.find(({ emoji }) => emoji === wish.emoji);
      const others = state.waiting.filter(other => other !== same);
      return { ...state, waiting: same && same.active !== wish.active ? others : [...others, wish] };
    }
    case 'settle': {
      if (state.kind !== 'sending' || state.ticket !== event.ticket) return state;
      const { sent, waiting, refused } = state;
      const { outcome, next } = event;
      if (outcome.kind === 'done') {
        return sending(next, waiting.filter(({ emoji, active }) => emoji !== sent.emoji || active !== sent.active), refused);
      }
      const failure = { wishes: [...refused?.wishes ?? [], sent], outcome };
      return outcome.kind === 'refused' && (outcome.error === 'limitReached' || outcome.error === 'invalid')
        ? sending(next, waiting.filter(({ emoji }) => emoji !== sent.emoji), failure)
        : { kind: 'failed', outcome, wishes: [...failure.wishes, ...waiting] };
    }
    case 'retry':
      return state.kind === 'failed' ? sending(event.ticket, state.wishes) : state;
    case 'clear':
      return state.kind === 'failed' ? still : state;
  }
}

function sending(ticket: symbol, [sent, ...waiting]: readonly Wish[], refused?: Failure): ReactionState {
  if (sent) return { kind: 'sending', ticket, sent, waiting, refused };
  return refused ? { kind: 'failed', ...refused } : still;
}
