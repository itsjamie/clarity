import { expect, it } from 'vitest';
import { adapt, interval, type ShareQuality } from './share-quality-machine';

const auto: ShareQuality = { kind: 'auto' };
const good = { kind: 'sample', speech: false, loss: 0.01 } as const;

it('limits a lossy screen and waits for three consecutive healthy windows', () => {
  const limited = adapt(auto, { ...good, loss: 0.05 });
  expect(limited).toEqual({ kind: 'limited', reason: 'video', healthy: 0 });
  const recovering = adapt(adapt(limited, good), good);
  expect(recovering).toMatchObject({ kind: 'limited', healthy: 2 });
  expect(adapt(recovering, { ...good, loss: undefined })).toEqual(limited);
  expect(adapt(recovering, { ...good, loss: 0.02 })).toEqual(limited);
  expect(adapt(recovering, { ...good, decoded: 0 })).toEqual(limited);
  expect(adapt(recovering, { ...good, decoded: 1 })).toEqual(auto);
  expect(adapt(auto, { ...good, decoded: 0, loss: 0.05 })).toEqual(limited);
  expect(adapt(recovering, good)).toEqual(auto);
  expect(adapt(auto, good)).toBe(auto);
});

it('recovers on a still picture that sends too few packets for a loss rate', () => {
  const limited = adapt(auto, { ...good, loss: 0.05 });
  const still = { kind: 'sample', speech: false, quiet: 'clean', decoded: 1 } as const;
  const once = adapt(limited, still);
  expect(once).toMatchObject({ healthy: 1 });
  // Nothing at all was sent, which proves neither health nor a stall.
  expect(adapt(once, { ...still, quiet: 'idle', decoded: 0 })).toBe(once);
  expect(adapt(once, { ...still, decoded: 0 })).toEqual(limited);
  expect(adapt(adapt(once, still), still)).toEqual(auto);
  const before = { timestamp: 100, ssrc: 1, packetsReceived: 20, packetsLost: 1, bytesReceived: 10 };
  expect(interval({ ...before, timestamp: 2100, packetsReceived: 23 }, before).quiet).toBe('clean');
  expect(interval({ ...before, timestamp: 2100 }, before).quiet).toBe('idle');
  expect(interval({ ...before, timestamp: 2100, packetsReceived: 23, packetsLost: 2 }, before).quiet).toBeUndefined();
  expect(interval({ ...before, timestamp: 2100, packetsReceived: 40 }, before).quiet).toBeUndefined();
});

it('takes no packet for lost that was sent again, unless the connection is too narrow', () => {
  const before = { timestamp: 100, ssrc: 1, packetsReceived: 0, packetsLost: 0, bytesReceived: 0 };
  const after = (packetsReceived: number, packetsLost: number, retransmittedPacketsReceived?: number) =>
    interval({ ...before, timestamp: 2100, packetsReceived, packetsLost, retransmittedPacketsReceived }, before);
  expect(after(92, 8, 8).loss).toBe(0);
  expect(after(92, 8, 3).loss).toBe(0.05);
  expect(after(92, 8, 20).loss).toBe(0);
  // Not every browser tells.
  expect(after(92, 8).loss).toBe(0.08);
  expect(after(80, 20, 20).loss).toBe(0.2);
  expect(after(3, 1, 1).quiet).toBe('clean');
  expect(after(3, 1).quiet).toBeUndefined();
});

it('protects speech even without video samples and preserves manual savings', () => {
  const pressure = { kind: 'sample', speech: true } as const;
  const limited = adapt(auto, pressure);
  expect(limited).toEqual({ kind: 'limited', reason: 'speech', healthy: 0 });
  expect(adapt(limited, { kind: 'auto' })).toBe(limited);
  const low = adapt(limited, { kind: 'saving' });
  expect(low.kind).toBe('saving');
  expect(adapt(low, good)).toBe(low);
  expect(adapt(low, pressure)).toBe(low);
  expect(adapt(low, { kind: 'auto' })).toEqual(auto);
});

it('reports interval rates without attributing counter resets or tiny samples to loss', () => {
  const before = { timestamp: 100, ssrc: 1, packetsReceived: 20, packetsLost: 1, bytesReceived: 10, framesDecoded: 4 };
  const now = { timestamp: 2100, ssrc: 1, packetsReceived: 115, packetsLost: 6, bytesReceived: 250010, framesDecoded: 64 };
  expect(interval(now, before)).toEqual({ fps: 30, decoded: 60, kbps: 1000, loss: 0.05 });
  expect(interval({ ...now, timestamp: 2200, framesDecoded: 5 }, before)).toMatchObject({ fps: 0, decoded: 1 });
  expect(interval({ ...now, framesDecoded: 0 }, before)).toMatchObject({ fps: undefined, decoded: 0 });
  expect(interval({ ...now, framesDecoded: undefined }, before).decoded).toBe(0);
  expect(interval(now)).toEqual({});
  for (const change of [{ timestamp: 50 }, { timestamp: 15000 }, { ssrc: 2 }, { packetsReceived: 0 }, { bytesReceived: 0 }]) {
    expect(interval({ ...now, ...change }, before)).toEqual({});
  }
  expect(interval({ ...now, packetsReceived: 21 }, before).loss).toBeUndefined();
  expect(interval({ ...now, packetsLost: 0 }, before).loss).toBe(0);
});
