import { advanceWatch, checkWatch, type LinkWatch } from './link-watch-machine';

const at = (seconds: number) => ({ monotonic: seconds * 1000, wall: seconds * 1000 });
const initial: LinkWatch = { kind: 'authenticating' };
const connected = advanceWatch(initial, at(0), { type: 'authenticated' });
const probe = { type: 'probe', requestId: 'probe' } as const;
const probing = advanceWatch(connected, at(30), probe);
const frame = { type: 'received', replyTo: null } as const;
const reply = { type: 'received', replyTo: 'probe' } as const;

describe('signaling socket liveness', () => {
  it('waits for authentication and probes only after silence', () => {
    expect(checkWatch(initial, at(40))).toBe('wait');
    expect(advanceWatch(initial, at(40), frame)).toBe(initial);
    expect(checkWatch(connected, at(30))).toBe('probe');
    const active = advanceWatch(connected, at(20), frame);
    expect(checkWatch(active, at(49))).toBe('wait');
    expect(advanceWatch(active, at(49), probe)).toBe(active);
    expect(checkWatch(active, at(50))).toBe('probe');
  });

  it('requires the matching response and never postpones an outstanding probe', () => {
    expect(probing.kind).toBe('probing');
    expect(advanceWatch(probing, at(34), probe)).toBe(probing);
    expect(advanceWatch(probing, at(35), { ...reply, replyTo: 'stale' })).toBe(probing);
    expect(advanceWatch(probing, at(39), reply)).toEqual({ kind: 'listening', since: at(39) });
    const lost = advanceWatch(probing, at(40), reply);
    expect(lost.kind).toBe('lost');
    expect(advanceWatch(lost, at(41), { type: 'authenticated' }).kind).toBe('lost');
    expect(checkWatch(probing, { wall: 41_000, monotonic: 30_000 })).toBe('lost');
    expect(checkWatch(probing, { wall: 0, monotonic: 40_000 })).toBe('lost');
  });
});
