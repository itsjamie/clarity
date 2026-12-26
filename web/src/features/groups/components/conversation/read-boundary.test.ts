import { describe, expect, it } from 'vitest';
import { readPoint } from './read-boundary';

describe('visible read boundary', () => {
  const marker = { left: 20, width: 320, top: 640, height: 1 };
  const viewport = { offsetLeft: 0, offsetTop: 0, width: 360, height: 800 };

  it('waits for the keyboard to uncover the full marker', () => {
    expect(readPoint(marker, { ...viewport, height: 640.5 })).toBeUndefined();
    expect(readPoint(marker, viewport)).toEqual({ x: 180, y: 640.5 });
  });

  it('accounts for panning on both axes without scaling the hit-test coordinates', () => {
    const zoom = { ...viewport, width: 180, height: 400 };
    expect(readPoint(marker, { ...zoom, offsetLeft: 20 })).toBeUndefined();
    expect(readPoint(marker, { ...zoom, offsetTop: 300 })).toBeUndefined();
    expect(readPoint(marker, { ...zoom, offsetTop: 300, offsetLeft: 20 })).toEqual({ x: 180, y: 640.5 });
    expect(readPoint(marker, { ...zoom, offsetTop: 641, offsetLeft: 20 })).toBeUndefined();
  });

  it('ignores collapsed markers', () => {
    expect(readPoint({ ...marker, width: 0 }, viewport)).toBeUndefined();
    expect(readPoint({ ...marker, height: 0 }, viewport)).toBeUndefined();
  });
});
