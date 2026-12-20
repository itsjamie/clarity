import { advanceDeadline, beginSession, nextCheck } from './session-deadline-machine';

const now = (seconds: number) => ({ wall: 100_000 + seconds * 1000, monotonic: seconds * 1000 });
const initial = beginSession(now(0));
const auth = { type: 'authenticated', seconds: 120 } as const;
const active = advanceDeadline(initial, auth, now(0));
const recovering = advanceDeadline(active, { type: 'lost' }, now(10));
const check = { type: 'check' } as const;

describe('session deadlines', () => {
  it('bounds initial authentication even across connection attempts', () => {
    expect(advanceDeadline(initial, { type: 'lost' }, now(35))).toBe(initial);
    expect(advanceDeadline(initial, { type: 'snapshot', seconds: 100 }, now(40))).toBe(initial);
    expect(advanceDeadline(initial, auth, now(60))).toEqual({ kind: 'ended', reason: 'lost' });
  });

  it('does not reset grace on failed reconnects, snapshots or late authentication', () => {
    expect(nextCheck(recovering, now(20))).toBe(50_000);
    expect(advanceDeadline(recovering, { type: 'lost' }, now(35))).toBe(recovering);
    expect(advanceDeadline(recovering, { type: 'snapshot', seconds: 150 }, now(40))).toEqual(recovering);
    const ended = advanceDeadline(recovering, auth, now(70));
    expect(ended).toEqual({ kind: 'ended', reason: 'lost' });
    expect(advanceDeadline(ended, auth, now(80))).toBe(ended);
    expect(nextCheck(ended, now(80))).toBe(0);
  });

  it('clears recovery without extending room life on timely reauthentication', () => {
    expect(advanceDeadline(recovering, auth, now(69))).toEqual(active);
    expect(advanceDeadline(active, check, now(119))).toBe(active);
    expect(nextCheck(active, now(119))).toBe(1000);
  });

  it('honors shorter snapshots and immediate expiry before recovery', () => {
    const shorter = advanceDeadline(recovering, { type: 'snapshot', seconds: 2 }, now(12));
    expect(advanceDeadline(shorter, check, now(14))).toEqual({ kind: 'ended', reason: 'expired' });
    expect(advanceDeadline(initial, { ...auth, seconds: 0 }, now(1))).toEqual({ kind: 'ended', reason: 'expired' });
  });

  it('expires after sleep or a backwards wall clock jump', () => {
    for (const sample of [{ wall: 220_000, monotonic: 1 }, { wall: 0, monotonic: 120_000 }]) {
      expect(advanceDeadline(active, check, sample)).toEqual({ kind: 'ended', reason: 'expired' });
    }
  });
});
