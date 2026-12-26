import { expect, it } from 'vitest';
import { floating, freeCorner, screenWindows, type ScreenPlace, type ScreenWindows } from './screen-window-machine';

const popup = (slot: number) => ({ kind: 'popup', slot, host: {} as Window, body: {} as HTMLElement } as const);
const native = () => ({ kind: 'native', host: {} as HTMLVideoElement } as const);
const open = (windows: ScreenWindows, id: string, place: ScreenPlace) => screenWindows(windows, { kind: 'open', id, place });
const back = (windows: ScreenWindows, id: string, host: object) => screenWindows(windows, { kind: 'back', id, host });

it('tracks four independent corners, reuses a vacancy and ignores a late close from the last window', () => {
  let windows: ScreenWindows = new Map();
  for (let i = 0; i < 4; i++) {
    expect(freeCorner(windows)).toBe(i);
    windows = open(windows, String(i), popup(i));
  }
  expect(freeCorner(windows)).toBeUndefined();
  const old = windows.get('1')!;
  expect(open(windows, '1', native())).toBe(windows);
  const three = back(windows, '1', old.host);
  expect(freeCorner(three)).toBe(1);
  expect([...three.keys()]).toEqual(['0', '2', '3']);
  const again = open(three, '1', popup(1));
  expect(back(again, '1', old.host)).toBe(again);
  expect(back(three, '1', old.host)).toBe(three);
});

it('the browser can replace its native window without closing separate ones', () => {
  const first = native();
  const second = native();
  const one = open(new Map(), 'a', first);
  const together = open(one, 'b', popup(0));
  const replaced = open(together, 'c', second);
  expect([...replaced.keys()]).toEqual(['b', 'c']);
  expect(back(replaced, 'a', first.host)).toBe(replaced);
  expect(back(replaced, 'c', second.host).size).toBe(1);
});

it('a blocked press keeps the picture inline and its expiry cannot close a successful retry', () => {
  const blocked = { kind: 'blocked', host: {} } as const;
  const refused = open(new Map(), 'a', blocked);
  expect(floating(refused.get('a'))).toBeUndefined();
  expect(back(refused, 'a', blocked.host).size).toBe(0);
  const retry = open(refused, 'a', popup(0));
  expect(back(retry, 'a', blocked.host)).toBe(retry);
  expect(floating(retry.get('a'))?.kind).toBe('popup');
});
