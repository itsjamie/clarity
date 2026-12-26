import type { ChannelMessage } from '@/generated/protocol';

/** A message that someone wants to see. A reply does not say which message it
 * answers, only who wrote it and how it begins. */
export type Goal =
  | { kind: 'message'; id: string }
  | { kind: 'original'; reply: string; author: string; excerpt: string };

/**
 * Going to a message of the history.
 * Resting has no goal. Seeking reads older messages until the goal is among
 * them, so it can take a while and can be stopped. Found has it on screen, where
 * it stands out until rest. Missing says that it is not there: the history
 * ended, or it goes back too far. Rest ends every state, and a new goal replaces
 * the one before. A read that fails also ends seeking, because the history says
 * so and offers to try again. Deleted says for a moment that a message went away
 * under someone who had something open for it. It never ends seeking. No terminal
 * state.
 */
export type Jump =
  | { kind: 'resting' }
  | { kind: 'seeking'; goal: Goal }
  | { kind: 'found'; id: string }
  | { kind: 'missing' }
  | { kind: 'deleted' };

/** What is loaded of the history. */
export interface Loaded { messages: readonly ChannelMessage[]; hasOlder: boolean; failed: boolean }

export type JumpEvent =
  | { kind: 'seek'; goal: Goal }
  | { kind: 'loaded'; loaded: Loaded }
  | { kind: 'deleted' }
  | { kind: 'rest' };

export const resting: Jump = { kind: 'resting' };

/** This many messages are worth looking through for one that someone pressed. */
const FAR = 1500;

export function jumpTransition(jump: Jump, event: JumpEvent): Jump {
  switch (event.kind) {
    case 'rest': return resting;
    case 'seek': return { kind: 'seeking', goal: event.goal };
    case 'deleted': return jump.kind === 'seeking' ? jump : { kind: 'deleted' };
    case 'loaded': {
      if (jump.kind !== 'seeking') return jump;
      const { messages, hasOlder, failed } = event.loaded;
      const id = find(jump.goal, messages);
      if (id) return { kind: 'found', id };
      if (failed) return resting;
      return hasOlder && messages.length < FAR ? jump : { kind: 'missing' };
    }
  }
}

/** The original is the closest message before the reply that reads like it. */
function find(goal: Goal, messages: readonly ChannelMessage[]) {
  if (goal.kind === 'message') return messages.find(({ id }) => id === goal.id)?.id;
  const reply = messages.findIndex(({ id }) => id === goal.reply);
  return messages.slice(0, Math.max(0, reply)).reverse().find(({ author, body }) => author === goal.author && excerptOf(body) === goal.excerpt)?.id;
}

/** The start of a message on one line, like the server quotes it. */
export function excerptOf(body: string) {
  const line = body.split(/\p{White_Space}+/u).filter(Boolean).join(' ');
  const letters = Array.from(line);
  return letters.length > 120 ? letters.slice(0, 120).join('') + '…' : line;
}
