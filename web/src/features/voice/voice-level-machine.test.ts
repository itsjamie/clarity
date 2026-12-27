import { measure, playoutTime, type Level } from './voice-level-machine';

const quiet: Level = { kind: 'quiet', since: 0 };
const sample = (level: Level, now: number, timestamp: number, audioLevel?: number) =>
  measure(level, { kind: 'sample', now, sources: [{ timestamp, ...(audioLevel === undefined ? {} : { audioLevel }) }] });

it('lights the same recent packet with absolute Chromium timestamps and relative playout times', () => {
  const origin = 1798262939994;
  for (const stamp of [origin + 8287, 8287]) {
    expect(sample(quiet, 8298, playoutTime(stamp, origin), 0.2)).toEqual({ kind: 'speaking', last: 8287 });
  }
});

it('expires speech from the playout timestamp even if a receiver keeps returning the packet', () => {
  expect(sample(quiet, 1, 1, 0.001).kind).toBe('quiet');
  const loud = sample(quiet, 100, 10, 0.1);
  expect(loud).toEqual({ kind: 'speaking', last: 10 });
  expect(sample(loud, 209, 200, 0)).toBe(loud);
  expect(sample(loud, 210, 10, 0.2).kind).toBe('quiet');
  expect(measure(loud, { kind: 'sample', now: 210, sources: [] }).kind).toBe('quiet');
  expect(sample(loud, 200, 180, 0.2)).toEqual({ kind: 'speaking', last: 180 });
});

it('ignores old and future packets and uses the newest synchronization source', () => {
  const reset = measure(sample(quiet, 10, 10, 0.9), { kind: 'reset', now: 50 });
  expect(sample(reset, 60, 40, 0.9).kind).toBe('quiet');
  expect(sample(reset, 60, 61, 0.9).kind).toBe('quiet');
  expect(measure(reset, { kind: 'sample', now: 100, sources: [
    { timestamp: 95, audioLevel: 0 }, { timestamp: 90, audioLevel: 0.8 },
  ] }).kind).toBe('quiet');
});

it('uses the fallback only while fresh packets omit the level', () => {
  const fallback = sample(quiet, 40, 30);
  expect(fallback.kind).toBe('fallback');
  expect(sample(fallback, 230, 30).kind).toBe('quiet');
  expect(sample(fallback, 90, 80, 0.2).kind).toBe('speaking');
  expect(sample(fallback, 90, 80, 0).kind).toBe('quiet');
  expect(measure(fallback, { kind: 'reset', now: 100 })).toEqual({ kind: 'quiet', since: 100 });
});
