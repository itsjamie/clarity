import type { Gif } from '@/generated/protocol';
import { layTiles, movingTiles } from './gif-tiles';

const gif = (width: number, height: number, still = true): Gif => ({ name: 'a.gif', title: '', width, height, still });

describe('layTiles', () => {
  it('fills its columns evenly, each picture with its own shape', () => {
    const { cells, height } = layTiles([gif(200, 100), gif(200, 200), gif(200, 200), gif(200, 100)], 328, 32);
    expect(cells).toEqual([
      { left: 0, top: 32, width: 160, height: 80 },
      { left: 168, top: 32, width: 160, height: 160 },
      { left: 0, top: 120, width: 160, height: 160 },
      { left: 168, top: 200, width: 160, height: 80 },
    ]);
    expect(height).toBe(288);
    expect(layTiles([], 328, 32)).toEqual({ cells: [], height: 32 });
    // A phone on its side has room for more.
    expect(layTiles(Array.from({ length: 5 }, () => gif(100, 100)), 824).cells.map(({ left, top }) => [left, top]))
      .toEqual([[0, 0], [208, 0], [416, 0], [624, 0], [0, 208]]);
  });

  it('moves nothing when more come', () => {
    const gifs = [[498, 281], [112, 200], [640, 452], [80, 1600], [1600, 80], [281, 498]].map(([width, height]) => gif(width!, height!));
    const { cells } = layTiles(gifs, 320);
    for (let count = 1; count < gifs.length; count++) expect(layTiles(gifs.slice(0, count), 320).cells).toEqual(cells.slice(0, count));
  });

  it('gives very wide and very high ones a size that someone can press and pass', () => {
    const [wide, high] = layTiles([gif(4096, 1), gif(1, 4096)], 328).cells;
    expect([wide!.height, high!.height]).toEqual([64, 256]);
  });
});

describe('movingTiles', () => {
  const gifs = [true, false, false, true, false, false, false, false].map(still => gif(100, 100, still));
  const { cells } = layTiles(gifs, 208);
  /** Two tiles stand beside each other every 108 pixels. */
  const view = (top: number, height: number) => ({ top, width: 208, height });
  const moving = (top: number, height: number, pointed?: number, calm = false) => [...movingTiles(gifs, cells, view(top, height), { pointed, calm })].sort();

  it('moves what is on screen and has no still, four at most', () => {
    expect(moving(0, 90)).toEqual([1]);
    expect(moving(0, 900)).toEqual([1, 2, 4, 5]);
    // The first is out of view, and the next one gets its place.
    expect(moving(101, 900)).toEqual([2, 4, 5, 6]);
    expect(moving(99, 110)).toEqual([1, 2]);
  });

  it('moves the one that someone points at, and still no more than four', () => {
    expect(moving(0, 900, 0)).toEqual([0, 1, 2, 4]);
    expect(moving(0, 900, 7)).toEqual([1, 2, 4, 7]);
    expect(moving(0, 90, 1)).toEqual([1]);
  });

  it('moves only that one when nothing may move by itself', () => {
    expect(moving(0, 900, undefined, true)).toEqual([]);
    expect(moving(0, 900, 5, true)).toEqual([5]);
  });
});
