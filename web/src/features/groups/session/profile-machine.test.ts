import type { GroupError, GroupResponse, GroupSnapshot } from '@/generated/protocol';
import type { GroupsState } from './groups-machine';
import {
  PAUSE_MS, profileAfter, profileTransition, RETRY_MS, sharedAs, startProfile,
  type ProfileDevice, type ProfileEvent, type ProfileSync, type Shared,
} from './profile-machine';

const now = 1_000;
const own: ProfileDevice = { own: true, code: 'you', name: 'Mara', now };
const linked: ProfileDevice = { own: false, name: 'Laptop', now };
const nowhere: Shared = { kind: 'nowhere' };
const unlisted: Shared = { kind: 'unlisted' };
const as = (name: string): Shared => ({ kind: 'as', name });
const roster = (shared: Shared): ProfileEvent => ({ kind: 'roster', shared });
const checked: ProfileEvent = { kind: 'checked' };
const settled = (name = 'Mara'): ProfileSync => ({ kind: 'settled', name });
const due = (name = 'Mara', at = now, attempt = 0): ProfileSync => ({ kind: 'due', name, at, attempt });
const sending = (attempt = 1): ProfileSync => ({ kind: 'sending', name: 'Mara', attempt, requestId: 7 });

describe('shared name', () => {
  it('goes out from the own device only when the server has another', () => {
    const start = startProfile(true, 'Mara');
    expect(start).toEqual({ kind: 'unconfirmed' });
    expect(profileTransition(start, checked, own)).toBe(start);
    expect(profileTransition(start, roster(nowhere), own)).toBe(start);
    expect(profileTransition(start, roster(as('Mara')), own)).toEqual(settled());
    for (const shared of [as('Old'), as(''), unlisted]) {
      expect(profileTransition(start, roster(shared), own)).toEqual(due());
    }
    // Clearing the display name clears the shared one.
    expect(profileTransition(start, roster(as('Old')), { ...own, name: '' })).toEqual(due(''));
  });

  it('goes out from a linked or recovered device only after a rename on it', () => {
    const start = startProfile(false, 'Laptop');
    expect(profileTransition(start, checked, linked)).toBe(start);
    expect(profileTransition(start, roster(nowhere), linked)).toBe(start);
    const renamed = { ...linked, name: 'Mara' };
    for (const shared of [as('Old'), as(''), unlisted]) {
      const heard = profileTransition(start, roster(shared), linked);
      expect(heard).toEqual(settled('Laptop'));
      expect(profileTransition(heard, checked, renamed)).toEqual(due('Mara', now + PAUSE_MS));
    }
    // Renamed before the first roster arrived.
    const waiting = profileTransition(start, checked, renamed);
    expect(waiting).toEqual({ kind: 'unconfirmed' });
    expect(profileTransition(waiting, roster(as('Old')), renamed)).toEqual(due());
  });

  it('never makes two devices take turns replacing it', () => {
    for (const device of [own, { ...linked, name: 'Mara' }]) {
      const state = settled();
      for (const shared of [as('Other'), as(''), unlisted]) {
        expect(profileTransition(state, roster(shared), device)).toBe(state);
      }
    }
  });

  it('waits until typing pauses', () => {
    const state = settled();
    expect(profileTransition(state, checked, own)).toBe(state);
    const typed = profileTransition(state, checked, { ...own, name: 'Mara K' });
    expect(typed).toEqual(due('Mara K', now + PAUSE_MS));
    const later = now + 1_000;
    expect(profileTransition(typed, checked, { ...own, name: 'Mara K', now: later })).toBe(typed);
    expect(profileTransition(typed, checked, { ...own, name: 'Mara Ko', now: later }))
      .toEqual(due('Mara Ko', later + PAUSE_MS));
  });

  it('follows the roster while it waits', () => {
    const state = due('Mara', now + RETRY_MS, 1);
    expect(profileTransition(state, roster(as('Mara')), own)).toEqual(settled());
    expect(profileTransition(state, roster(nowhere), own)).toEqual({ kind: 'unconfirmed' });
    for (const shared of [as('Old'), unlisted]) expect(profileTransition(state, roster(shared), own)).toBe(state);
  });

  it('is shared again in the next group after the last one', () => {
    const alone = profileTransition(settled(), roster(nowhere), own);
    expect(alone).toEqual({ kind: 'unconfirmed' });
    expect(profileTransition(alone, roster(as('')), own)).toEqual(due());
    const here = { ...linked, name: 'Mara' };
    expect(profileTransition(settled(), roster(nowhere), here)).toEqual({ kind: 'quiet', name: 'Mara' });
    expect(profileTransition(settled('Laptop'), roster(nowhere), here)).toEqual({ kind: 'unconfirmed' });
  });

  it('is sent once per request and ignores every other reply', () => {
    const sent = profileTransition(due('Mara', now, 1), { kind: 'sent', requestId: 7 }, own);
    expect(sent).toEqual(sending(2));
    for (const event of [checked, roster(nowhere), roster(as('Old')), roster(as('Mara')),
      { kind: 'sent', requestId: 8 }, { kind: 'answered', requestId: 8 }] satisfies ProfileEvent[]) {
      expect(profileTransition(sent, event, { ...own, name: 'Zed' })).toBe(sent);
    }
    for (const state of [startProfile(true, 'Mara'), startProfile(false, 'Mara'), settled(), due()]) {
      for (const event of [{ kind: 'answered', requestId: 7 }, { kind: 'lost' }] satisfies ProfileEvent[]) {
        expect(profileTransition(state, event, own)).toBe(state);
      }
      if (state.kind !== 'due') expect(profileTransition(state, { kind: 'sent', requestId: 7 }, own)).toBe(state);
    }
  });

  it('is never sent again after a refusal', () => {
    for (const error of [undefined, 'invalid', 'forbidden', 'notFound', 'conflict', 'limitReached'] satisfies (GroupError | undefined)[]) {
      const state = profileTransition(sending(), { kind: 'answered', requestId: 7, error }, own);
      expect(state).toEqual(settled());
      expect(profileTransition(state, roster(as('Old')), own)).toBe(state);
    }
  });

  it('is tried three times at most on a busy server or a lost connection', () => {
    for (const event of [
      { kind: 'answered', requestId: 7, error: 'unavailable' }, { kind: 'answered', requestId: 7, error: 'rateLimited' },
      { kind: 'lost' },
    ] satisfies ProfileEvent[]) {
      for (const attempt of [1, 2]) {
        expect(profileTransition(sending(attempt), event, own)).toEqual(due('Mara', now + RETRY_MS, attempt));
      }
      expect(profileTransition(sending(3), event, own)).toEqual(settled());
    }
    // Another name gets its own attempts.
    expect(profileTransition(due('Mara', now + RETRY_MS, 2), checked, { ...own, name: 'Zed' }))
      .toEqual(due('Zed', now + PAUSE_MS));
  });

  it('follows a change made while sending once the reply is in', () => {
    const renamed = { ...own, name: 'Zed' };
    for (const event of [{ kind: 'answered', requestId: 7 }, { kind: 'lost' }] satisfies ProfileEvent[]) {
      expect(profileTransition(sending(), event, renamed)).toEqual(due('Zed', now + PAUSE_MS));
    }
  });
});

describe('what a roster says about the shared name', () => {
  const group = (name?: string, code = 'you'): GroupSnapshot => ({
    id: 'g', name: 'Friends', channels: [], bans: [], invites: [], showPresence: false,
    members: [{ code, name, role: 'member', blocked: false, online: false }],
  });
  const direct = (state: 'incoming' | 'outgoing' | 'active' | 'archived', name?: string): GroupSnapshot => ({
    ...group(), id: 'dm', members: [], direct: { peer: 'dan', state, name },
  });

  it('counts only one that shows names and admits this account', () => {
    expect(sharedAs([], 'you')).toEqual(nowhere);
    expect(sharedAs([group()], 'you')).toEqual(nowhere);
    expect(sharedAs([group('')], 'you')).toEqual(as(''));
    // A direct message names only the other person.
    for (const name of ['Dan', '']) expect(sharedAs([direct('active', name)], 'you')).toEqual(unlisted);
    expect(sharedAs([direct('active')], 'you')).toEqual(nowhere);
    for (const state of ['incoming', 'outgoing', 'archived'] as const) {
      expect(sharedAs([direct(state, 'Dan')], 'you')).toEqual(nowhere);
    }
    expect(sharedAs([direct('active', 'Dan'), group('Mara')], 'you')).toEqual(as('Mara'));
  });

  it('counts on a linked device that does not know the code of its account', () => {
    expect(sharedAs([group('Mara')])).toEqual(unlisted);
    expect(sharedAs([group()])).toEqual(nowhere);
  });

  it('turns each step of the socket into events', () => {
    const view = { groups: [group('Old')], notice: { kind: 'none' } } as const;
    const ready: GroupsState = { kind: 'ready', groups: [...view.groups], notice: view.notice };
    const asking = { type: 'setProfile', name: 'Mara' } as const;
    const pending = { ...ready, kind: 'pending', requestId: 7, command: asking, held: [] } satisfies GroupsState;
    const step = (sync: ProfileSync, prior: GroupsState, next: GroupsState, response?: GroupResponse) =>
      profileAfter(sync, prior, next, response, own);
    const start = startProfile(true, 'Mara');

    expect(step(start, { kind: 'connecting' }, { kind: 'authenticating' })).toBe(start);
    const waiting = step(start, { kind: 'loading', requestId: 1 }, ready);
    expect(waiting).toEqual(due());
    // Other requests on the same roster change nothing.
    const reading: GroupsState = { ...pending, command: { type: 'list' } };
    expect(step(waiting, ready, reading)).toBe(waiting);
    expect(step(waiting, reading, ready, { requestId: 7, result: { type: 'error', error: 'unavailable' } })).toBe(waiting);
    const sent = step(waiting, ready, pending);
    expect(sent).toEqual(sending());
    // A push arrives before the reply, and the socket holds another command.
    expect(step(sent, pending, { ...pending, groups: [group('Other')], held: [{ type: 'list' }] })).toBe(sent);

    const saved: GroupsState = { ...ready, groups: [group('Mara')] };
    const answer = (error?: GroupError): GroupResponse => ({
      requestId: 7, result: error ? { type: 'error', error } : { type: 'ok', reply: { type: 'snapshot', groups: saved.groups } },
    });
    expect(step(sent, pending, saved, answer())).toEqual(settled());
    expect(step(sent, pending, ready, answer('invalid'))).toEqual(settled());
    expect(step(sent, pending, ready, answer('rateLimited'))).toEqual(due('Mara', now + RETRY_MS, 1));
    const lost = step(sent, pending, { kind: 'failed', error: 'connection' });
    expect(lost).toEqual(due('Mara', now + RETRY_MS, 1));
    // The server applied it, but the connection went before the reply.
    expect(step(lost, { kind: 'loading', requestId: 8 }, saved)).toEqual(settled());
    expect(step(settled(), ready, { ...ready, groups: [] })).toEqual({ kind: 'unconfirmed' });
  });
});
