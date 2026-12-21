import { expect, it } from 'vitest';
import { worstConcealment } from './microphone-quality';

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
