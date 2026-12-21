import { expect, it } from 'vitest';
import { gapReading, worstConcealment } from './microphone-quality';

it('distinguishes interrupted measurements from zero decoded silence before rounding', () => {
  const gaps = Array.from({ length: 11 }, () => 0);
  expect(gapReading({ elapsed: 1.8, gaps })).toEqual({
    meterMs: 1800, referenceGapMs: 0, micGapMs: 0, displayGapMs: 0,
  });
  expect(gapReading({ elapsed: 1.7999, gaps }).micGapMs).toBeNull();
  expect(gapReading({ elapsed: 2, gaps: gaps.slice(1) }).micGapMs).toBeNull();
  gaps[8] = 17;
  gaps[9] = 29;
  expect(gapReading({ elapsed: 2, gaps })).toMatchObject({ micGapMs: 17, displayGapMs: 29 });
  gaps[10] = 1;
  expect(gapReading({ elapsed: 2, gaps })).toMatchObject({ micGapMs: null, displayGapMs: null });
});

it('fails a single severely concealed microphone even when eight peers are healthy', () => {
  const peers = Array.from({ length: 8 }, () => ({ samples: 96000, concealed: 0 }));
  const measure = (concealed: number) => worstConcealment([...peers, { samples: 96000, concealed }]);
  expect(measure(25344)).toEqual({ percent: 26.4, excessive: true });
  expect(measure(9600).excessive).toBe(true);
  expect(measure(9599).excessive).toBe(false);
});

it('rejects missing, reset or contradictory microphone counters', () => {
  expect(() => worstConcealment([])).toThrow();
  for (const [samples, concealed] of [[0, 0], [100, -1], [100, 101], [NaN, 0]] as const) {
    expect(() => worstConcealment([{ samples, concealed }])).toThrow();
  }
});
