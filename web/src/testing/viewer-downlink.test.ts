import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { MotionTraffic, ViewerDownlink } from './viewer-downlink';

beforeEach(() => { vi.useFakeTimers({ toFake: ['performance', 'setTimeout', 'clearTimeout'] }); });
afterEach(() => { vi.useRealTimers(); });

function packet(flags: number, source = 0xf0000012) {
  const bytes = new Uint8Array(1204).subarray(4);
  bytes[0] = 0x80;
  bytes[1] = flags;
  new DataView(bytes.buffer, bytes.byteOffset).setUint32(8, source);
  return bytes;
}

it('observes only primary Motion RTP without filtering other traffic', () => {
  const link = new ViewerDownlink();
  const motion = new MotionTraffic(0xf0000012);
  const deliver = vi.fn();
  const dtls = packet(224);
  dtls[0] = 23;
  for (const bytes of [dtls, packet(200), packet(224, 12), packet(224).slice(0, 11), packet(96), packet(224)]) {
    motion.receive(link, bytes, deliver);
  }
  expect(deliver).toHaveBeenCalledTimes(6);
  expect(motion.snapshot(0xf0000012)).toEqual({ arrivals: 2, markers: 1, drops: 0, sent: 2, sentMarkers: 1 });
  expect(() => motion.snapshot(12)).toThrow('Motion stream changed');
});

it('separates queued frame markers from packets that overflow the shared FIFO', () => {
  const link = new ViewerDownlink();
  const motion = new MotionTraffic(0xf0000012);
  const deliver = vi.fn();
  link.limit(1200);
  link.receive(10_800, deliver);
  motion.receive(link, packet(224), deliver);
  motion.receive(link, packet(224), deliver);
  const queued = motion.snapshot(0xf0000012);
  link.limit(0);
  expect(queued).toEqual({ arrivals: 2, markers: 2, drops: 1, sent: 0, sentMarkers: 0 });
  expect(motion.snapshot(0xf0000012)).toEqual({ ...queued, sent: 1, sentMarkers: 1 });
  expect(deliver).toHaveBeenCalledTimes(2);
});

it('serializes transports on one budget and drops arrivals beyond 80 ms', () => {
  const link = new ViewerDownlink();
  const packets: string[] = [];
  link.limit(1200);
  link.receive(1200, () => packets.push('audio'));
  link.receive(10_800, () => packets.push('video'));
  link.receive(1, () => packets.push('overflow'));
  vi.advanceTimersByTime(7);
  expect(packets).toEqual([]);
  vi.advanceTimersByTime(1);
  expect(packets).toEqual(['audio']);
  vi.advanceTimersByTime(72);
  expect(packets).toEqual(['audio', 'video']);
  expect(link.counters()).toMatchObject({ delivered: 12_000, dropped: 1 });
});

it('releasing a cap cannot let new traffic overtake pending packets or send twice', () => {
  const link = new ViewerDownlink();
  const packets: number[] = [];
  link.limit(1200);
  link.receive(1200, () => packets.push(1));
  link.receive(600, () => packets.push(2));
  link.limit(0);
  link.receive(1, () => packets.push(3));
  expect(packets).toEqual([1, 2, 3]);
  vi.runAllTimers();
  expect(link.counters().delivered).toBe(1801);
  expect(packets).toEqual([1, 2, 3]);
});

it('cutting a route discards traffic still in flight', () => {
  const link = new ViewerDownlink();
  const deliver = vi.fn();
  link.limit(1200);
  link.receive(1000, deliver);
  link.discard();
  link.limit(0);
  vi.runAllTimers();
  expect(deliver).not.toHaveBeenCalled();
  expect(link.counters().delivered).toBe(0);
});
