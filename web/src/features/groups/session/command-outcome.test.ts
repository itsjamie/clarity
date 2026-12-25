import type { GroupResponse, GroupSnapshot } from '@/generated/protocol';
import { canRetry, commandTransition, settled, type CommandState } from './command-outcome';
import type { GroupsState, LocalCommand } from './groups-machine';

const groups: GroupSnapshot[] = [];
const rename = { type: 'rename', groupId: 'g', name: 'New' } as const;
const kick = { type: 'kick', groupId: 'g', code: 'clr-1' } as const;
const list = { type: 'list' } as const;
const ready: GroupsState = { kind: 'ready', groups, notice: { kind: 'none' } };
const pending = (command: LocalCommand, held: LocalCommand[] = []): GroupsState =>
  ({ kind: 'pending', requestId: 4, command, held, groups, notice: { kind: 'none' } });
const reply = (result: GroupResponse['result'], requestId = 4): GroupResponse => ({ requestId, result });
const ok = { type: 'ok', reply: { type: 'snapshot', groups } } as const;

describe('command outcomes', () => {
  it('settles a command only from its own reply', () => {
    const state = pending(rename, [kick]);
    expect(settled(ready, ready, reply(ok))).toEqual([]);
    expect(settled(state, { ...state, groups: [] } as GroupsState, reply(ok, 0))).toEqual([]);
    // The one behind it is still waiting for its turn.
    expect(settled(state, ready, reply(ok))).toEqual([[rename, { kind: 'done' }]]);
    expect(settled(state, ready, reply({ type: 'error', error: 'forbidden' })))
      .toEqual([[rename, { kind: 'refused', error: 'forbidden' }]]);
  });

  it('tells a command that was lost on the way from one that was never sent', () => {
    const lost: GroupsState = { kind: 'failed', error: 'connection' };
    expect(settled(pending(rename, [kick, list]), lost)).toEqual([
      [rename, { kind: 'unconfirmed' }],
      [kick, { kind: 'unsent', reason: 'offline' }],
      [list, { kind: 'unsent', reason: 'offline' }],
    ]);
    // A reply that makes no sense closes the socket without an answer.
    expect(settled(pending(rename), lost, reply(ok))).toEqual([[rename, { kind: 'unconfirmed' }]]);
    expect(settled(pending({ type: 'recover', token: 't' }), { kind: 'recovered', publicKey: 'k' }, reply(ok)))
      .toEqual([[{ type: 'recover', token: 't' }, { kind: 'done' }]]);
  });

  it('offers a retry only when the same command could still succeed', () => {
    expect(canRetry({ kind: 'done' })).toBe(false);
    expect(canRetry({ kind: 'unconfirmed' })).toBe(true);
    // Someone may leave private browsing or make room in it.
    for (const reason of ['offline', 'noProfile'] as const) expect(canRetry({ kind: 'unsent', reason })).toBe(true);
    for (const reason of ['stale', 'withdrawn', 'outdated'] as const) expect(canRetry({ kind: 'unsent', reason })).toBe(false);
    for (const error of ['unavailable', 'rateLimited'] as const) expect(canRetry({ kind: 'refused', error })).toBe(true);
    for (const error of ['forbidden', 'notFound', 'invalid'] as const) expect(canRetry({ kind: 'refused', error })).toBe(false);
  });
});

describe('a control and its command', () => {
  const idle: CommandState = { kind: 'idle' };
  const ticket = Symbol('first');
  const running = commandTransition(idle, { kind: 'run', ticket, command: rename });

  it('runs one command at a time and ends with its outcome', () => {
    expect(running).toEqual({ kind: 'running', ticket, command: rename });
    expect(commandTransition(running, { kind: 'run', ticket: Symbol('second'), command: kick })).toBe(running);
    expect(commandTransition(running, { kind: 'settle', ticket, outcome: { kind: 'done' } })).toEqual(idle);
    const failed = commandTransition(running, { kind: 'settle', ticket, outcome: { kind: 'refused', error: 'conflict' } });
    expect(failed).toEqual({ kind: 'failed', command: rename, outcome: { kind: 'refused', error: 'conflict' } });
    expect(commandTransition(failed, { kind: 'clear' })).toEqual(idle);
    expect(commandTransition(failed, { kind: 'run', ticket, command: rename })).toEqual(running);
  });

  it('ignores the outcome of a command it no longer waits for', () => {
    const outcome = { kind: 'unconfirmed' } as const;
    expect(commandTransition(running, { kind: 'settle', ticket: Symbol('old'), outcome })).toBe(running);
    expect(commandTransition(idle, { kind: 'settle', ticket, outcome })).toBe(idle);
    const cleared = commandTransition(running, { kind: 'clear' });
    expect(commandTransition(cleared, { kind: 'settle', ticket, outcome })).toBe(cleared);
    expect(commandTransition(idle, { kind: 'clear' })).toBe(idle);
  });
});
