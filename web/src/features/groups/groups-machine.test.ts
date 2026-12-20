import type { GroupCommand, GroupResult, GroupSnapshot } from '@/generated/protocol';
import { transition, type GroupsState } from './groups-machine';

const group: GroupSnapshot = {
  id: 'id', name: 'Friends', members: [], bans: [], channels: [],
  invites: [{ id: 'invite', expiresAt: 123 }],
};
const snapshot: GroupResult = { type: 'ok', reply: { type: 'snapshot', groups: [group] } };
const error: GroupResult = { type: 'error', error: 'forbidden' };
const list: GroupCommand = { type: 'list' };
const create: GroupCommand = { type: 'createInvite', groupId: 'id', ttlSeconds: 60 };
const request = (state: GroupsState, command: GroupCommand) =>
  transition(state, { kind: 'request', command, requestId: 1 });
const reply = (state: GroupsState, result: GroupResult, requestId = 1) =>
  transition(state, { kind: 'response', response: { requestId, result } });

const connecting: GroupsState = { kind: 'connecting' };
const auth = transition(connecting, { kind: 'challenge' });
const loading = request(auth, list);
const ready = reply(loading, snapshot);
const pending = request(ready, create);
const invited = reply(pending, {
  type: 'ok', reply: { type: 'inviteCreated', groups: [group], token: 'secret', inviteId: 'invite' },
});

describe('private group state', () => {
  it('allows only list after authentication and only one request at a time', () => {
    expect(request(connecting, list)).toBe(connecting);
    expect(auth.kind).toBe('authenticating');
    expect(request(auth, create)).toBe(auth);
    expect(loading.kind).toBe('loading');
    expect(reply(loading, snapshot, 2)).toBe(loading);
    expect(ready).toEqual({ kind: 'ready', groups: [group], notice: { kind: 'none' } });
    expect(pending.kind).toBe('pending');
    expect(request(pending, list)).toBe(pending);
    expect(reply(pending, snapshot, 2)).toBe(pending);
    expect(reply(ready, snapshot)).toBe(ready);
    expect(reply(pending, snapshot)).toEqual(ready);
  });

  it('discards the view on failed refresh or disconnect and ignores retired responses', () => {
    for (const state of [loading, request(ready, list)]) {
      expect(reply(state, error)).toEqual({ kind: 'failed', error: 'forbidden' });
    }
    for (const state of [connecting, auth, loading, ready, pending, invited]) {
      const failed = transition(state, { kind: 'disconnect' });
      expect(failed).toEqual({ kind: 'failed', error: 'connection' });
      expect(reply(failed, snapshot)).toBe(failed);
    }
  });

  it('retains the view and explains refused changes until dismissed', () => {
    const refused = reply(pending, error);
    expect(refused).toEqual({ kind: 'ready', groups: [group], notice: { kind: 'error', error: 'forbidden' } });
    expect(reply(request(refused, list), snapshot)).toEqual(refused);
    expect(transition(refused, { kind: 'dismiss' })).toEqual(ready);
  });

  it('hides the one-use token on dismissal, mutation, or removal during refresh', () => {
    expect(invited).toMatchObject({ notice: { kind: 'invite', token: 'secret', groupId: 'id' } });
    expect(reply(request(invited, list), snapshot)).toEqual(invited);
    expect(transition(invited, { kind: 'dismiss' })).toEqual(ready);
    expect(request(invited, create)).toEqual(pending);
    const refresh = request(invited, list);
    for (const groups of [[], [{ ...group, invites: [] }], [{ ...group, invites: [{ id: 'different', expiresAt: 123 }] }]]) {
      expect(reply(refresh, { type: 'ok', reply: { type: 'snapshot', groups } }))
        .toEqual({ kind: 'ready', groups, notice: { kind: 'none' } });
    }
  });
});
