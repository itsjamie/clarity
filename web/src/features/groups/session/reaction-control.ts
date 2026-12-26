import type { ChannelMessage } from '@/generated/protocol';
import { reactionCommand, sameConversation, type ChannelState, type Conversation, type Wish } from './channel-machine';
import { canRetry, type Outcome } from './command-outcome';
import { explain } from './errors';
import type { LocalCommand } from './groups-machine';
import { reactionTransition, type ReactionEvent, type ReactionState } from './reaction-machine';

interface Session {
  getSnapshot: () => { chat: ChannelState };
  send: (command: LocalCommand) => Promise<Outcome>;
  /** Hears how a command ended whose message is no longer on screen. */
  report: (command: LocalCommand, outcome: Outcome) => void;
}

/** What a message shows of the presses that the server does not have yet. */
export interface ReactionView {
  wishes: readonly Wish[];
  /** Why the last ones went back, in words. */
  failure?: string;
  /** Tries them again. Missing when that cannot help. */
  retry?: () => void;
}

const nothing: ReactionView = { wishes: [] };

/** Carries out what someone does with the reactions of one message. It goes on
 * when the message leaves the screen, so the last press counts then too. */
export class ReactionControl {
  #state: ReactionState = { kind: 'still' };
  #view = nothing;
  #target?: { at: Conversation; message: ChannelMessage };
  readonly #listeners = new Set<() => void>();

  constructor(private readonly session: Session) {}

  getSnapshot = () => this.#view;
  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  };

  press = (at: Conversation, message: ChannelMessage, wish: Wish) => {
    this.#target = { at, message };
    this.#apply({ kind: 'press', ticket: Symbol(), wish, single: !message.emojiReactions });
  };
  clear = () => this.#apply({ kind: 'clear' });

  async #send(ticket: symbol, wish: Wish) {
    const { at, message } = this.#target!;
    const { chat } = this.session.getSnapshot();
    const shown = chat.kind === 'page' && sameConversation(chat.query, at) ? chat : undefined;
    // An older server compares the revision, and an edit may have come in between.
    const current = shown?.page.messages.find(({ id }) => id === message.id) ?? message;
    const command = reactionCommand(at, current, wish, shown);
    const outcome: Outcome = command ? await this.session.send(command) : { kind: 'unsent', reason: 'stale' };
    if (command && outcome.kind !== 'done' && this.#listeners.size === 0) this.session.report(command, outcome);
    this.#apply({ kind: 'settle', ticket, outcome, next: Symbol() });
  }

  #apply(event: ReactionEvent) {
    const prior = this.#state;
    const next = reactionTransition(prior, event);
    if (next === prior) return;
    this.#state = next;
    this.#view = next.kind === 'still' ? nothing : next.kind === 'sending' ? { wishes: [next.sent, ...next.waiting] } : {
      wishes: [], failure: explain({ type: 'react' }, next.outcome),
      ...(canRetry(next.outcome) && { retry: () => this.#apply({ kind: 'retry', ticket: Symbol() }) }),
    };
    if (next.kind === 'sending' && (prior.kind !== 'sending' || prior.ticket !== next.ticket)) void this.#send(next.ticket, next.sent);
    this.#listeners.forEach(listener => listener());
  }
}
