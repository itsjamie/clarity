import { expect, it } from 'vitest';
import { motionPattern, movingDetail } from './motion-pattern';

function frame(x: number, bright = 255, dark = 0) {
  const marker = Array.from({ length: 960 }, (_, i) => i >= x && i < x + 96 ? 255 : 0);
  return motionPattern(marker, marker.map((red, i) => red && ((i - x) % 16 < 8 ? dark : bright)));
}

it('recognizes compressed detail at both ends of a wrapped trajectory', () => {
  expect(frame(864)).toEqual({ left: 864, contrast: 1 });
  expect(movingDetail([frame(864, 230, 20), undefined, frame(0)])).toBe(true);
});

it('rejects frozen, jittering, blurred, inverted and missing markers', () => {
  expect(movingDetail([frame(42), frame(42), frame(43)])).toBe(false);
  expect(movingDetail([frame(0), frame(100, 190, 90), frame(200, 0, 255)])).toBe(false);
  expect(frame(900)).toBeUndefined();
  expect(frame(960)).toBeUndefined();
  expect(motionPattern([], [])).toBeUndefined();
});
