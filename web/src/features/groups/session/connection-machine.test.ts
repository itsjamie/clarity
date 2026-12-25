import { connectionTransition, lastRoster, lostAccess, type Connection, type ConnectionEvent } from './connection-machine';

const roster = { groups: [], canCreateGroup: true };
const steps = (...events: ConnectionEvent[]) => events.reduce(connectionTransition, { kind: 'closed' } as Connection);
const connecting = steps({ kind: 'open' });
const online = steps({ kind: 'open' }, { kind: 'confirmed' });

describe('connection to the group server', () => {
  it('shows the last roster until the next socket confirms one', () => {
    expect(connecting).toEqual({ kind: 'connecting', attempt: 0, denied: false });
    expect(online).toEqual({ kind: 'online' });
    const lost = connectionTransition(online, { kind: 'lost', roster });
    expect(lost).toEqual({ kind: 'reconnecting', attempt: 0, last: roster });
    expect(lastRoster(lost)).toBe(roster);
    const again = connectionTransition(lost, { kind: 'lost' });
    expect(again).toEqual({ kind: 'reconnecting', attempt: 1, last: roster });
    expect(connectionTransition(again, { kind: 'confirmed' })).toEqual(online);
    expect(lastRoster(online)).toBeUndefined();
  });

  it('keeps counting attempts before the first roster', () => {
    expect(connectionTransition(connecting, { kind: 'lost' })).toEqual({ kind: 'connecting', attempt: 1, denied: false });
    expect(lastRoster(connecting)).toBeUndefined();
    expect(connectionTransition(online, { kind: 'lost' })).toEqual(connecting);
  });

  it('drops the roster on a denial and asks once what is left', () => {
    for (const state of [online, connectionTransition(online, { kind: 'lost', roster }), connecting]) {
      const denied = connectionTransition(state, { kind: 'denied' });
      expect(denied).toEqual({ kind: 'connecting', attempt: 0, denied: true });
      expect(lastRoster(denied)).toBeUndefined();
      // A lost transport in between does not make the denial go away.
      const waiting = connectionTransition(denied, { kind: 'lost' });
      expect(connectionTransition(waiting, { kind: 'denied' })).toEqual({ kind: 'failed', error: 'accessChanged' });
      expect(connectionTransition(connectionTransition(denied, { kind: 'confirmed' }), { kind: 'denied' })).toEqual(denied);
    }
  });

  it('knows when this device may not use the account any more', () => {
    for (const error of ['forbidden', 'accessChanged'] as const) expect(lostAccess({ kind: 'failed', error })).toBe(true);
    for (const state of [connecting, online, { kind: 'failed', error: 'disabled' }, { kind: 'failed', error: 'connection' }] as const) expect(lostAccess(state)).toBe(false);
  });

  it('stops for an answer that trying again cannot change', () => {
    for (const error of ['forbidden', 'connection', 'disabled'] as const) {
      const failed = connectionTransition(connecting, { kind: 'failed', error });
      expect(failed).toEqual({ kind: 'failed', error });
      for (const event of [{ kind: 'lost', roster }, { kind: 'confirmed' }, { kind: 'denied' }] as const) {
        expect(connectionTransition(failed, event)).toBe(failed);
      }
      expect(connectionTransition(failed, { kind: 'open' })).toEqual(connecting);
    }
  });

  it('rests with the last roster and picks it up again', () => {
    const closed = connectionTransition(online, { kind: 'closed', roster });
    expect(closed).toEqual({ kind: 'closed', last: roster });
    expect(lastRoster(closed)).toBe(roster);
    expect(connectionTransition(closed, { kind: 'closed' })).toEqual(closed);
    for (const event of [{ kind: 'lost' }, { kind: 'denied' }, { kind: 'confirmed' }, { kind: 'failed', error: 'connection' }] as const) {
      expect(connectionTransition(closed, event)).toBe(closed);
    }
    const back = connectionTransition(closed, { kind: 'open' });
    expect(back).toEqual({ kind: 'reconnecting', attempt: 0, last: roster });
    expect(connectionTransition(back, { kind: 'open' })).toBe(back);
    expect(connectionTransition(back, { kind: 'closed' })).toEqual(closed);
    expect(steps({ kind: 'open' }, { kind: 'closed' })).toEqual({ kind: 'closed' });
  });
});
