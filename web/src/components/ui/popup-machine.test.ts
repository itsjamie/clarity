import { CLOSED, popupTransition, type Popup } from './popup-machine';

const trigger = document.createElement('button');
const row = document.createElement('div');

const opened: Popup = { kind: 'open', anchor: trigger, point: null, entry: 'panel', origin: trigger };
const summoned: Popup = { kind: 'open', anchor: row, point: { x: 4, y: 9 }, entry: 'first', origin: trigger };

describe('popupTransition', () => {
  it('opens at the trigger, which gets focus back', () => {
    expect(popupTransition(CLOSED, { kind: 'toggle', trigger, entry: 'panel' })).toEqual(opened);
  });

  it('opens beside what the trigger stands for, when that is larger', () => {
    expect(popupTransition(CLOSED, { kind: 'toggle', trigger, anchor: row, entry: 'panel' }))
      .toEqual({ ...opened, anchor: row });
  });

  it.each([opened, summoned])('closes an open panel when the trigger is used again', (popup) => {
    expect(popupTransition(popup, { kind: 'toggle', trigger, entry: 'first' })).toBe(CLOSED);
  });

  it.each([CLOSED, opened, summoned])('opens, or moves, where a context menu is asked for', (popup) => {
    const event = { kind: 'summon', over: row, point: { x: 4, y: 9 }, entry: 'first', origin: trigger } as const;
    expect(popupTransition(popup, event)).toEqual(summoned);
  });

  it.each([CLOSED, opened, summoned])('closes from anywhere', (popup) => {
    expect(popupTransition(popup, { kind: 'close' })).toBe(CLOSED);
  });
});
