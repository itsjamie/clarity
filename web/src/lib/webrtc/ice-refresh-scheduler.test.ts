import { IceRefreshScheduler } from './ice-refresh-scheduler';

it('uses server time despite local clock skew and ignores stale callbacks', () => {
  const callbacks: Array<() => void> = [];
  const delays: number[] = [];
  const requestRefresh = vi.fn();
  const scheduler = new IceRefreshScheduler({
    requestRefresh, now: () => 0,
    setTimer: (callback, delay) => { delays.push(delay); return callbacks.push(callback); },
    clearTimer: vi.fn(),
  });
  const now = '2026-01-01T00:00:00Z';
  scheduler.schedule('2026-01-01T01:00:00Z', now);
  scheduler.schedule('2026-01-01T00:00:20Z', now);
  expect(delays).toEqual([3540000, 10000]);
  callbacks[0]!();
  expect(requestRefresh).not.toHaveBeenCalled();
  callbacks[1]!();
  expect(requestRefresh).toHaveBeenCalledOnce();
  scheduler.stop();
  callbacks[2]!();
  expect(requestRefresh).toHaveBeenCalledOnce();
});
