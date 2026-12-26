import { barsOf, levelOf } from './bars';

/** 100 ms of a tone that is this loud, in decibels. */
const tone = (decibels: number) => Float32Array.from({ length: 4_800 }, (_, n) => Math.sin(n * 2 * Math.PI / 48) * 10 ** (decibels / 20) * Math.SQRT2);

// The numbers are those of the tests of the desktop.
it('has levels that start at a quiet room and show quiet speech', () => {
  expect(levelOf(new Float32Array(4_800))).toBe(0);
  expect([-70, -54, -50, -40, -29, -20, -6, -3.1].map(decibels => levelOf(tone(decibels)))).toEqual([0, 0, 3, 9, 16, 22, 31, 31]);
});

it('gives each of up to 64 pieces its own bar', () => {
  const rising = Array.from({ length: 64 }, (_, n) => Math.floor(n / 3));
  expect(barsOf(rising)).toEqual(rising);
  expect(barsOf([22, 9, 16])).toEqual([22, 9, 16]);
  expect(barsOf([])).toEqual([]);
});

it('shares 64 bars between more pieces, and a short word stays visible in a long silence', () => {
  const steps = Array.from({ length: 128 }, (_, n) => Math.floor(n / 5));
  expect(barsOf(steps)).toEqual(Array.from({ length: 64 }, (_, n) => Math.ceil((steps[2 * n]! + steps[2 * n + 1]!) / 2)));
  const word = Array.from({ length: 6_000 }, (_, n) => n === 3_000 ? 20 : 0);
  expect(barsOf(word).flatMap((bar, n) => bar ? [[n, bar]] : [])).toEqual([[32, 1]]);
});

it.each([65, 100, 127, 1_001])('counts each of %i pieces in one bar', pieces => {
  for (let loud = 0; loud < pieces; loud++) {
    const levels = Array.from({ length: pieces }, (_, n) => n === loud ? 31 : 0);
    expect(barsOf(levels).filter(bar => bar > 0)).toHaveLength(1);
  }
});
