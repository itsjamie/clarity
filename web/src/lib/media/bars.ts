/** How long a piece of sound is that has a level, in milliseconds. */
export const PIECE = 100;
/** A server takes no more bars. */
const BARS = 64;
const LOUDEST = 31;

/**
 * How loud 100 ms of sound are, from 0 to 31, and the bars of a voice message.
 * A message looks the same wherever it was recorded, so the desktop makes its
 * bars by the same steps (crates/clarity-media/src/record/bars.rs):
 *
 * 1. Cut the sound into pieces of 100 ms. The rest at the end is a piece too.
 * 2. The loudness of a piece is the root of the mean of the squares of its
 *    samples, which go from -1 to 1. In decibels that is 20 × log10(loudness).
 * 3. Its level is (decibels + 54) × 31 / 48, rounded to the nearest whole number
 *    and kept within 0 and 31. So -54 dB or less is 0, and -6 dB or more is 31.
 * 4. Up to 64 pieces have a bar each, as high as their level. More of them share
 *    64 bars: bar n, counted from 0, stands for the pieces from n × pieces / 64
 *    up to, but not with, (n + 1) × pieces / 64, both rounded down. It is as high
 *    as the mean of their levels, rounded up.
 */
export function levelOf(samples: Float32Array) {
  const decibels = 10 * Math.log10(samples.reduce((sum, sample) => sum + sample * sample, 0) / samples.length);
  return Math.max(0, Math.min(LOUDEST, Math.round((decibels + 54) * LOUDEST / 48)));
}

export function barsOf(levels: readonly number[]) {
  const count = Math.min(BARS, levels.length);
  return Array.from({ length: count }, (_, bar) => {
    const part = levels.slice(Math.floor(bar * levels.length / count), Math.floor((bar + 1) * levels.length / count));
    return Math.ceil(part.reduce((sum, level) => sum + level, 0) / part.length);
  });
}
