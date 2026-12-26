import { fireEvent } from '@testing-library/react';

import { ignoreSecondPress } from './second-press';

const below = document.createElement('button');
const heard = vi.fn((event: Event) => event.type);
for (const type of ['pointerdown', 'mousedown', 'click', 'keydown']) below.addEventListener(type, heard);

const click = (clientX: number, clientY = 0) => {
  heard.mockClear();
  for (const press of [fireEvent.pointerDown, fireEvent.mouseDown, fireEvent.click]) press(below, { clientX, clientY, detail: 1 });
  return heard.mock.results.map(({ value }: { value?: unknown }) => value);
};
const key = (key: string) => {
  heard.mockClear();
  fireEvent.keyDown(below, { key });
  return heard.mock.calls.length > 0;
};
const field = document.createElement('textarea');

beforeEach(() => {
  vi.useFakeTimers();
  document.body.append(below, field);
});
afterEach(() => {
  vi.runAllTimers();
  vi.useRealTimers();
});

it('takes the second click away from what lies below, but only at the same place', () => {
  ignoreSecondPress({ detail: 1, clientX: 100, clientY: 50 });
  expect(click(104, 48)).toEqual([]);
  vi.advanceTimersByTime(400);
  expect(click(100, 50)).toEqual(['pointerdown', 'mousedown', 'click']);
  ignoreSecondPress({ detail: 1, clientX: 100, clientY: 50 });
  expect(click(140, 50)).toHaveLength(3);
  // Now it is not the second one anymore.
  expect(click(100, 50)).toHaveLength(3);
  ignoreSecondPress({ detail: 1, clientX: 100, clientY: 50 });
  // The text field has the focus already, and someone may type.
  expect(key('Enter')).toBe(true);
  expect(click(100, 50)).toHaveLength(3);
});

it('takes a second Enter away from what has the focus now, and no other key', () => {
  ignoreSecondPress({ detail: 0 });
  expect(key('Enter')).toBe(false);
  vi.advanceTimersByTime(400);
  expect(key('Enter')).toBe(true);
  ignoreSecondPress({ detail: 0 });
  expect(key('a')).toBe(true);
  expect(key('Enter')).toBe(true);
  ignoreSecondPress({ detail: 0 });
  expect(click(0)).toHaveLength(3);
  expect(key('Enter')).toBe(true);
});

it('takes a second space away from a button, and never from someone who writes', () => {
  ignoreSecondPress({ detail: 0 });
  expect(key(' ')).toBe(false);
  // True when nobody prevents it, so the space is there.
  expect(fireEvent.keyDown(field, { key: ' ' })).toBe(true);
  expect(fireEvent.keyDown(field, { key: 'Enter' })).toBe(true);
});

it('counts a press again after text that came without a key', async () => {
  ignoreSecondPress({ detail: 1, clientX: 100, clientY: 50 });
  // This is what the press itself wrote.
  fireEvent.input(field);
  expect(click(100, 50)).toEqual([]);
  // No timer runs in between, because a busy page is late with those.
  await Promise.resolve();
  fireEvent.input(field);
  expect(click(100, 50)).toHaveLength(3);
});
