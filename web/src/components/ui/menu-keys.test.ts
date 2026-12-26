import { nextMenuItem } from './menu-keys';

const labels = ['Invite people', 'Group settings', 'Show me as online', 'Mark all read', 'Mute'];
const press = (at: number, key: string, typed = '') => nextMenuItem(labels, at, key, typed);

describe('nextMenuItem', () => {
  it('moves with the arrows and wraps around', () => {
    expect(press(0, 'ArrowDown')).toBe(1);
    expect(press(4, 'ArrowDown')).toBe(0);
    expect(press(1, 'ArrowUp')).toBe(0);
    expect(press(0, 'ArrowUp')).toBe(4);
  });

  it('enters at either end while the menu itself has focus', () => {
    expect(press(-1, 'ArrowDown')).toBe(0);
    expect(press(-1, 'ArrowUp')).toBe(4);
    expect(press(-1, 'm', 'm')).toBe(3);
  });

  it('jumps to the ends', () => {
    for (const key of ['Home', 'PageUp']) expect(press(2, key)).toBe(0);
    for (const key of ['End', 'PageDown']) expect(press(2, key)).toBe(4);
  });

  it('finds what is typed, in any case', () => {
    expect(press(0, 's', 's')).toBe(2);
    expect(press(0, 'u', 'MU')).toBe(4);
    expect(press(3, 'u', 'mu')).toBe(4);
  });

  it('stays on an item that still matches while more is typed', () => {
    expect(press(3, 'a', 'ma')).toBe(3);
  });

  it('walks through the items that start with a repeated letter', () => {
    expect(press(3, 'm', 'm')).toBe(4);
    expect(press(4, 'm', 'mm')).toBe(3);
  });

  it('takes items on the same line as one step up or down, and moves between them sideways', () => {
    // Three symbols, then two items of their own.
    const lines = [0, 0, 0, 1, 2];
    const go = (at: number, key: string) => nextMenuItem(labels, at, key, '', lines);
    expect([go(-1, 'ArrowDown'), go(1, 'ArrowDown'), go(3, 'ArrowDown'), go(4, 'ArrowDown')]).toEqual([0, 3, 4, 0]);
    expect([go(-1, 'ArrowUp'), go(1, 'ArrowUp'), go(3, 'ArrowUp'), go(4, 'ArrowUp')]).toEqual([4, 4, 0, 3]);
    expect([go(0, 'ArrowRight'), go(2, 'ArrowRight'), go(0, 'ArrowLeft'), go(1, 'ArrowLeft')]).toEqual([1, 0, 2, 0]);
    expect([go(3, 'ArrowRight'), go(-1, 'ArrowRight')]).toEqual([null, null]);
  });

  it('leaves other keys and an empty menu alone', () => {
    expect(press(0, 'Enter')).toBeNull();
    expect(press(0, 'x', 'x')).toBeNull();
    expect(nextMenuItem([], -1, 'ArrowDown', '')).toBeNull();
  });
});
