import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ViewerDownlink } from './viewer-downlink';

beforeEach(() => { vi.useFakeTimers({ toFake: ['performance', 'setTimeout', 'clearTimeout'] }); });
afterEach(() => { vi.useRealTimers(); });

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
