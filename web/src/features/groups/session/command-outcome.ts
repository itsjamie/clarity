import type { GroupError, GroupResponse } from '@/generated/protocol';
import type { GroupsState, LocalCommand } from './groups-machine';

/** How one command ended. Done and refused come from its own reply. An
 * unconfirmed command was sent, but the connection went before its reply, so
 * the server may have applied it. An unsent one never left this browser: there
 * was no connection, access changed while it waited, the user took it back, the
 * server is too old for it, or this browser keeps no profile that could send it. */
export type Outcome =
  | { kind: 'done' }
  | { kind: 'refused'; error: GroupError }
  | { kind: 'unconfirmed' }
  | { kind: 'unsent'; reason: 'offline' | 'stale' | 'withdrawn' | 'outdated' | 'noProfile' };

/** The commands that a state change finished, in the order they were given.
 * A command that waits behind this one stays open while the socket lives. */
export function settled(prior: GroupsState, next: GroupsState, response?: GroupResponse): [LocalCommand, Outcome][] {
  if (prior.kind !== 'pending') return [];
  if (next.kind === 'pending' && next.requestId === prior.requestId) return [];
  const over = next.kind === 'failed' || next.kind === 'recovered';
  const waiting = over ? prior.held.map((command): [LocalCommand, Outcome] => [command, { kind: 'unsent', reason: 'offline' }]) : [];
  return [[prior.command, answer(prior.requestId, next, response)], ...waiting];
}

function answer(requestId: number, next: GroupsState, response?: GroupResponse): Outcome {
  if (response?.requestId !== requestId) return { kind: 'unconfirmed' };
  if (response.result.type === 'error') return { kind: 'refused', error: response.result.error };
  // A reply that failed validation says nothing about the change itself.
  return next.kind === 'failed' ? { kind: 'unconfirmed' } : { kind: 'done' };
}

/** Trying the same command again can help only when nothing about the command
 * was wrong. An unconfirmed one may already have been applied. */
export function canRetry(outcome: Outcome) {
  switch (outcome.kind) {
    case 'done': return false;
    case 'refused': return outcome.error === 'unavailable' || outcome.error === 'rateLimited';
    case 'unconfirmed': return true;
    case 'unsent': return outcome.reason === 'offline' || outcome.reason === 'noProfile';
  }
}

/**
 * One control's own command. Idle has none. Run starts a ticket, and only the
 * outcome with that ticket ends it, in idle when it is done and in failed
 * otherwise. Running again replaces a failure. A second run while one is
 * running changes nothing, so a double click cannot send twice. Clear forgets
 * a failure, and forgets a running command without canceling it. No terminal
 * state.
 */
export type CommandState =
  | { kind: 'idle' }
  | { kind: 'running'; ticket: symbol; command: LocalCommand }
  | { kind: 'failed'; command: LocalCommand; outcome: Exclude<Outcome, { kind: 'done' }> };

export type CommandEvent =
  | { kind: 'run'; ticket: symbol; command: LocalCommand }
  | { kind: 'settle'; ticket: symbol; outcome: Outcome }
  | { kind: 'clear' };

export function commandTransition(state: CommandState, event: CommandEvent): CommandState {
  switch (event.kind) {
    case 'run':
      return state.kind === 'running' ? state : { kind: 'running', ticket: event.ticket, command: event.command };
    case 'settle':
      if (state.kind !== 'running' || state.ticket !== event.ticket) return state;
      return event.outcome.kind === 'done' ? { kind: 'idle' }
        : { kind: 'failed', command: state.command, outcome: event.outcome };
    case 'clear':
      return state.kind === 'idle' ? state : { kind: 'idle' };
  }
}
