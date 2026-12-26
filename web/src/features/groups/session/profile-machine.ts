import type { GroupError, GroupResponse, GroupSnapshot } from '@/generated/protocol';
import type { GroupsState } from './groups-machine';

/** Settings can save every keystroke. Send once typing stops. */
export const PAUSE_MS = 2_000;
export const RETRY_MS = 30_000;
const MAX_ATTEMPTS = 3;

/**
 * Whether the name people see in your groups still has to follow this
 * device's display name. `group_profile.rs` is the same machine on the desktop.
 * It has a connection of its own for this, so after the third attempt it tries
 * again with the next roster. Here the request shares the socket with all of
 * Groups, so a server that fails on it must not keep ending the session.
 *
 * Quiet is a linked or recovered device before its first roster. It leaves the
 * account's name alone, so two devices never keep replacing each other's.
 * Unconfirmed has a name to compare but no roster with names yet. An older
 * server closes the socket on the unknown command, so nothing is sent before
 * one. Settled has nothing to send while the display name stays `name`: the
 * server has it, refused it or failed three times. Due sends `name` at `at`,
 * after `attempt` failed requests. Sending waits for the reply to `requestId`
 * and ignores any other.
 *
 *   quiet       --display name changed-->      unconfirmed
 *   quiet       --roster with names-->         settled
 *   unconfirmed --roster has the name-->       settled
 *   unconfirmed --roster has another-->        due now
 *   settled     --display name changed-->      due after a pause
 *   settled     --roster without names-->      unconfirmed on the account's own
 *                                              device, else quiet
 *   due         --display name changed-->      due after a pause, first attempt
 *   due         --roster has the name-->       settled
 *   due         --roster without names-->      unconfirmed
 *   due         --sent-->                      sending
 *   sending     --accepted or refused-->       settled
 *   sending     --busy or connection lost-->   due in 30 seconds, settled after
 *                                              the third attempt
 *
 * Everything else changes nothing. A roster with another name leaves settled
 * alone: another device chose that name, or the server refused this one. The
 * display name is compared after every event, so a change made while sending
 * is found with the reply. The state outlives a socket, so a reconnect sends
 * nothing again. Another identity or account starts over. No terminal state.
 */
export type ProfileSync =
  | { kind: 'quiet'; name: string }
  | { kind: 'unconfirmed' }
  | { kind: 'settled'; name: string }
  | { kind: 'due'; name: string; at: number; attempt: number }
  | { kind: 'sending'; name: string; attempt: number; requestId: number };

export type ProfileEvent =
  /** Nothing happened, but the display name may have changed. */
  | { kind: 'checked' }
  | { kind: 'roster'; shared: Shared }
  | { kind: 'sent'; requestId: number }
  | { kind: 'answered'; requestId: number; error?: GroupError }
  | { kind: 'lost' };

/** This device at the moment of an event. */
export interface ProfileDevice {
  /** False on a linked or recovered device. */
  own: boolean;
  /** The account's friend code, if this device knows it. */
  code?: string;
  /** The display name in the form that `shareableName` gives. */
  name: string;
  now: number;
}

/** What a confirmed roster says about the name this account shares. Nowhere:
 * the server has no names, or the account is in nothing that shows one.
 * Unlisted: there are names, but none is marked as this account's. A direct
 * message names only the other person. */
export type Shared = { kind: 'nowhere' | 'unlisted' } | { kind: 'as'; name: string };

export function sharedAs(groups: readonly GroupSnapshot[], code?: string): Shared {
  const named = groups.flatMap(group => group.members).filter(member => typeof member.name === 'string');
  const name = named.find(member => member.code === code)?.name;
  if (name !== undefined) return { kind: 'as', name };
  // A request or an archive alone does not let the account set a name.
  const messaging = groups.some(({ direct }) => direct?.state === 'active' && typeof direct.name === 'string');
  return { kind: named.length || messaging ? 'unlisted' : 'nowhere' };
}

export function startProfile(own: boolean, name: string): ProfileSync {
  return own ? { kind: 'unconfirmed' } : { kind: 'quiet', name };
}

export function profileTransition(state: ProfileSync, event: ProfileEvent, device: ProfileDevice): ProfileSync {
  const next = advance(state, event, device);
  const { name, now } = device;
  if (next.kind === 'unconfirmed' || next.kind === 'sending' || next.name === name) return next;
  return next.kind === 'quiet' ? { kind: 'unconfirmed' } : { kind: 'due', name, at: now + PAUSE_MS, attempt: 0 };
}

function advance(state: ProfileSync, event: ProfileEvent, device: ProfileDevice): ProfileSync {
  switch (event.kind) {
    case 'checked':
      return state;
    case 'roster':
      return heard(state, event.shared, device);
    case 'sent':
      return state.kind === 'due'
        ? { kind: 'sending', name: state.name, attempt: state.attempt + 1, requestId: event.requestId } : state;
    case 'answered':
      if (state.kind !== 'sending' || state.requestId !== event.requestId) return state;
      return event.error === 'unavailable' || event.error === 'rateLimited'
        ? again(state, device.now) : { kind: 'settled', name: state.name };
    case 'lost':
      return state.kind === 'sending' ? again(state, device.now) : state;
  }
}

function heard(state: ProfileSync, shared: Shared, { own, name, now }: ProfileDevice): ProfileSync {
  const nowhere = shared.kind === 'nowhere';
  switch (state.kind) {
    case 'quiet':
      return nowhere ? state : { kind: 'settled', name: state.name };
    case 'unconfirmed':
      if (nowhere) return state;
      return shared.kind === 'as' && shared.name === name
        ? { kind: 'settled', name } : { kind: 'due', name, at: now, attempt: 0 };
    case 'settled':
      return nowhere ? startProfile(own, state.name) : state;
    case 'due':
      if (nowhere) return { kind: 'unconfirmed' };
      return shared.kind === 'as' && shared.name === state.name ? { kind: 'settled', name: state.name } : state;
    case 'sending':
      return state;
  }
}

function again({ name, attempt }: { name: string; attempt: number }, now: number): ProfileSync {
  return attempt < MAX_ATTEMPTS ? { kind: 'due', name, at: now + RETRY_MS, attempt } : { kind: 'settled', name };
}

/** What one step of the group socket means for the shared name. */
export function profileAfter(sync: ProfileSync, prior: GroupsState, next: GroupsState,
  response: GroupResponse | undefined, device: ProfileDevice): ProfileSync {
  const asked = request(prior);
  const asks = request(next);
  if (asked !== undefined && asks !== asked) {
    const result = response?.requestId === asked ? response.result : undefined;
    const error = result?.type === 'error' ? result.error : undefined;
    sync = profileTransition(sync, result ? { kind: 'answered', requestId: asked, error } : { kind: 'lost' }, device);
  }
  if (asks !== undefined && asks !== asked) sync = profileTransition(sync, { kind: 'sent', requestId: asks }, device);
  const groups = roster(next);
  if (groups && groups !== roster(prior)) {
    sync = profileTransition(sync, { kind: 'roster', shared: sharedAs(groups, device.code) }, device);
  }
  return sync;
}

function request(state: GroupsState) {
  return state.kind === 'pending' && state.command.type === 'setProfile' ? state.requestId : undefined;
}

function roster(state: GroupsState) {
  return state.kind === 'ready' || state.kind === 'pending' ? state.groups : undefined;
}
