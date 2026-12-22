import type { GroupCommand, GroupResult, GroupSnapshot } from '@/generated/protocol';
import { transition, type GroupsState } from './groups-machine';

const group: GroupSnapshot = {
  id: 'id', name: 'Friends', members: [], bans: [], channels: [], showPresence: false,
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
  it('rejects stale direct actions, malformed replies and pending channel access', () => {
    const peer = 'friend';
    const shared = { ...group, members: [{ code: peer, role: 'member' as const, blocked: false, online: false }] };
    const direct = { ...group, id: 'pair', direct: { peer, state: 'outgoing' as const } };
    const requestDm = { type: 'requestDirect', groupId: group.id, code: peer } as const;
    const accept = { type: 'acceptDirect', id: direct.id } as const;
    const dismiss = { type: 'dismissDirect', id: direct.id } as const;
    const view = (...groups: GroupSnapshot[]) => reply(loading, { type: 'ok', reply: { type: 'snapshot', groups } });
    const outgoing = view(shared, direct);
    expect(request(outgoing, requestDm)).toBe(outgoing);
    expect(request(outgoing, accept)).toBe(outgoing);
    expect(request(outgoing, dismiss)).toMatchObject({ kind: 'pending' });
    const incoming = view({ ...direct, direct: { peer, state: 'incoming' }, channels: [{ id: 'c', kind: 'text', name: 'messages' }] });
    expect(request(incoming, dismiss)).toMatchObject({ kind: 'pending' });
    expect(request(incoming, { type: 'history', groupId: direct.id, channelId: 'c' })).toBe(incoming);
    expect(reply(request(incoming, accept), { type: 'ok', reply: { type: 'blocks', codes: [] } })).toMatchObject({ kind: 'failed' });
    const active = view({ ...direct, direct: { peer, state: 'active' } });
    expect(request(active, dismiss)).toBe(active);
    expect(request(active, accept)).toBe(active);
    const end = { type: 'endDirect', id: direct.id } as const;
    const erase = { type: 'eraseArchive', id: direct.id } as const;
    expect(request(active, end)).toMatchObject({ kind: 'pending' });
    expect(request(active, erase)).toBe(active);
    const archive = { ...direct, direct: { peer, state: 'archived' as const } };
    const retired = view(archive);
    expect(request(retired, end)).toBe(retired);
    expect(request(retired, dismiss)).toBe(retired);
    expect(request(retired, accept)).toBe(retired);
    expect(request(retired, erase)).toMatchObject({ kind: 'pending' });
    expect(request(view(shared, archive), requestDm)).toMatchObject({ kind: 'pending' });
    const blocked = view({ ...shared, members: shared.members.map(member => ({ ...member, blocked: true })) });
    expect(request(blocked, requestDm)).toBe(blocked);
    const recovery = reply(request(ready, { type: 'issueRecovery' }), { type: 'ok', reply: { type: 'recoveryIssued', token: 'secret' } });
    expect(reply(recovery, { type: 'ok', reply: { type: 'snapshot', groups: [archive] } }, 0)).toMatchObject({ notice: { kind: 'recovery' } });
    expect(reply(recovery, { type: 'ok', reply: { type: 'snapshot', groups: [direct] } }, 0)).toMatchObject({ notice: { kind: 'none' } });
  });

  it('applies only snapshot pushes without completing requests and retires invalidated secrets', () => {
    const empty: GroupResult = { type: 'ok', reply: { type: 'snapshot', groups: [] } };
    for (const state of [loading, auth, connecting, transition(ready, { kind: 'disconnect' })]) {
      expect(reply(state, empty, 0)).toBe(state);
    }
    for (const state of [pending, invited]) {
      expect(reply(state, snapshot, 0)).toEqual(state);
      expect(reply(state, empty, 0)).toEqual({ ...state, groups: [], notice: { kind: 'none' } });
      expect(reply(state, error, 0)).toBe(state);
      expect(reply(state, { type: 'ok', reply: { type: 'recoveryIssued', token: 'bad' } }, 0)).toBe(state);
    }
  });

  it('clears cached voice locations on a signer block until a new snapshot', () => {
    const member = { code: 'account', role: 'member' as const, blocked: false, online: true, voiceChannelId: 'lounge' };
    const known = reply(loading, { type: 'ok', reply: { type: 'snapshot', groups: [{ ...group, members: [member] }] } });
    const hidden = reply(request(known, { type: 'block', code: 'device' }),
      { type: 'ok', reply: { type: 'blocks', codes: ['device'] } });
    if (hidden.kind !== 'ready') throw new Error('expected groups');
    expect(hidden.groups[0]?.members[0]).toEqual({ code: 'account', role: 'member', blocked: false, online: false });
  });

  it('shows only matching block results and allows review after leaving the final group', () => {
    const code = 'clr-BCDE-FGHI';
    const blocks: GroupResult = { type: 'ok', reply: { type: 'blocks', codes: [code] } };
    const adding = request(ready, { type: 'block', code });
    expect(reply(adding, blocks, 2)).toBe(adding);
    expect(reply(adding, snapshot).kind).toBe('failed');
    expect(reply(loading, blocks).kind).toBe('failed');
    const shown = reply(adding, blocks);
    expect(shown).toMatchObject({ notice: { kind: 'blocks', codes: [code] } });
    const empty = reply(request(shown, list), { type: 'ok', reply: { type: 'snapshot', groups: [] } });
    expect(empty).toMatchObject({ groups: [], notice: { kind: 'blocks', codes: [code] } });
    expect(reply(request(empty, { type: 'listBlocks' }), blocks)).toEqual(empty);
    expect(reply(request(empty, { type: 'unblock', code }), { type: 'ok', reply: { type: 'blocks', codes: [] } }))
      .toMatchObject({ groups: [], notice: { kind: 'blocks', codes: [] } });
    expect(transition(shown, { kind: 'dismiss' })).toEqual(ready);
  });

  it('displays only requested recovery codes and drops them on dismissal or loss of membership', () => {
    const issued: GroupResult = { type: 'ok', reply: { type: 'recoveryIssued', token: 'offline' } };
    const creating = request(ready, { type: 'issueRecovery' });
    const shown = reply(creating, issued);
    expect(shown).toMatchObject({ notice: { kind: 'recovery', token: 'offline' } });
    expect(reply(request(shown, list), snapshot)).toEqual(shown);
    expect(reply(request(shown, list), { type: 'ok', reply: { type: 'snapshot', groups: [] } })).toMatchObject({ notice: { kind: 'none' } });
    expect(transition(shown, { kind: 'dismiss' })).toEqual(ready);
    expect(reply(pending, issued).kind).toBe('failed');
    expect(reply(creating, snapshot).kind).toBe('failed');
  });

  it('switches only for a matching recovery and retires the old socket', () => {
    const recovered: GroupResult = { type: 'ok', reply: { type: 'recovered', publicKey: 'primary' } };
    const recovering = request(ready, { type: 'recover', token: 'offline' });
    expect(reply(recovering, recovered, 2)).toBe(recovering);
    expect(reply(pending, recovered).kind).toBe('failed');
    expect(transition(recovering, { kind: 'response', linked: true, response: { requestId: 1, result: recovered } }).kind).toBe('failed');
    const switched = reply(recovering, recovered);
    expect(switched).toEqual({ kind: 'recovered', publicKey: 'primary' });
    expect(transition(switched, { kind: 'disconnect' })).toBe(switched);
  });

  it('accepts device lists only after device requests and clears them on membership loss', () => {
    const devices: GroupResult = { type: 'ok', reply: { type: 'devices', publicKeys: ['key'] } };
    const querying = request(ready, { type: 'listDevices' });
    const listed = reply(querying, devices);
    expect(listed).toMatchObject({ groups: [group], notice: { kind: 'devices', publicKeys: ['key'] } });
    expect(reply(request(listed, list), snapshot)).toEqual(listed);
    expect(reply(request(listed, list), { type: 'ok', reply: { type: 'snapshot', groups: [] } }))
      .toMatchObject({ notice: { kind: 'none' } });
    expect(reply(loading, devices).kind).toBe('failed');
    expect(reply(querying, snapshot).kind).toBe('failed');
  });

  it('treats only a refused list as lost access on a linked device', () => {
    const refuse = (state: GroupsState) =>
      transition(state, { kind: 'response', linked: true, response: { requestId: 1, result: error } });
    expect(refuse(pending)).toEqual({ kind: 'ready', groups: [group], notice: { kind: 'error', error: 'forbidden' } });
    expect(refuse(request(ready, list))).toEqual({ kind: 'failed', error: 'forbidden' });
  });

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

  it('holds one command during a request and leaves it to the client after the reply', () => {
    const held = transition(pending, { kind: 'hold', command: create });
    expect(held).toMatchObject({ kind: 'pending', held: create });
    expect(transition(held, { kind: 'hold', command: list })).toBe(held);
    expect(transition(ready, { kind: 'hold', command: create })).toBe(ready);
    expect(transition(loading, { kind: 'hold', command: create })).toBe(loading);
    expect(reply(held, snapshot)).toEqual(ready);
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

  it('keeps the view through a busy refresh and explains only a manual one', () => {
    for (const code of ['unavailable', 'rateLimited'] as const) {
      const busy = { type: 'error', error: code } as const;
      expect(reply(request(invited, list), busy)).toEqual(invited);
      const manual = transition(ready, { kind: 'request', requestId: 1, command: { type: 'list', source: 'manual' } });
      expect(reply(manual, busy)).toMatchObject({ kind: 'ready', groups: [group], notice: { kind: 'error', error: code } });
      expect(reply(loading, busy)).toEqual({ kind: 'failed', error: code });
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

describe('voice grant validation', () => {
  it('matches refreshes to the current command and never puts relay credentials in the view', () => {
    const renewing = request(invited, { type: 'refreshVoice' });
    const renewed: GroupResult = { type: 'ok', reply: {
      type: 'voiceRefreshed', serverTimestamp: '2030-01-01T00:00:00Z',
      ice: { expiresAt: '2030-01-01T00:01:00Z', iceServers: [
        { urls: ['turn:relay.test'], username: 'fixture', credential: 'temporary' },
      ] },
    } };
    expect(reply(renewing, renewed)).toEqual(invited);
    expect(reply(renewing, renewed, 3)).toBe(renewing);
    expect(reply(renewing, snapshot).kind).toBe('failed');
    expect(reply(pending, renewed).kind).toBe('failed');
  });
  it('leaves a refused relay renewal to voice recovery', () => {
    const renewing = request(invited, { type: 'refreshVoice' });
    for (const code of ['unavailable', 'rateLimited', 'forbidden'] as const) {
      expect(reply(renewing, { type: 'error', error: code })).toEqual(invited);
    }
  });
  const command = { type: 'joinVoice', groupId: 'g', channelId: 'c' } as const;
  const grant = { type: 'voiceJoined', groupId: 'g', channelId: 'c', token: 'secret' } as const;
  const result = { type: 'ok', reply: grant } as const;
  const joining = request(ready, command);
  it('never puts the token in view state and rejects unexpected or mismatched grants', () => {
    expect(reply(joining, result)).toEqual(ready);
    expect(reply(joining, result, 2)).toBe(joining);
    expect(reply(joining, snapshot).kind).toBe('failed');
    expect(reply(loading, result).kind).toBe('failed');
    expect(reply(pending, result).kind).toBe('failed');
    for (const mismatch of [{ groupId: 'other' }, { channelId: 'other' }, { token: '' }]) {
      expect(reply(joining, { type: 'ok', reply: { ...grant, ...mismatch } }).kind).toBe('failed');
    }
    expect(reply(request(ready, { type: 'leaveVoice' }), snapshot)).toEqual(ready);
    expect(reply(request(ready, { type: 'leaveVoice' }), result).kind).toBe('failed');
  });
  it('keeps a one-time code on screen while voice leaves and joins again', () => {
    const coded: GroupsState = { kind: 'ready', groups: [group], notice: { kind: 'recovery', token: 'secret' } };
    const refused = { type: 'error', error: 'rateLimited' } as const;
    const same = { type: 'ok', reply: { type: 'snapshot', groups: coded.groups } } as const;
    const leaving = request(coded, { type: 'leaveVoice' });
    expect(leaving).toMatchObject({ notice: coded.notice });
    expect(reply(leaving, same)).toEqual(coded);
    expect(reply(leaving, refused)).toEqual(coded);
    expect(reply(request(ready, { type: 'leaveVoice' }), refused)).toMatchObject({ notice: { kind: 'error' } });
    for (const outcome of [result, refused]) expect(reply(request(coded, command), outcome)).toEqual(coded);
  });
  it('keeps group access when voice is unavailable or refused, on linked devices too', () => {
    expect(reply(joining, { type: 'error', error: 'unavailable' })).toEqual(ready);
    expect(transition(joining, { kind: 'response', linked: true, response: { requestId: 1, result: error } })).toEqual(ready);
  });
});
