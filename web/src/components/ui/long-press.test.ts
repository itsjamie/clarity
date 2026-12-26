import { fireEvent } from '@testing-library/react';

import { onLongPress } from './long-press';

const finger = { pointerType: 'touch', isPrimary: true, clientX: 40, clientY: 12 };
const around = vi.fn();
const within = vi.fn();
let abort: AbortController;
let outer: HTMLElement;
let inner: HTMLElement;

beforeEach(() => {
  vi.clearAllMocks();
  vi.useFakeTimers();
  abort = new AbortController();
  outer = document.createElement('article');
  inner = outer.appendChild(document.createElement('button'));
  onLongPress(outer, around, abort.signal);
  onLongPress(inner, within, abort.signal);
});
afterEach(() => vi.useRealTimers());

it('is for the inner one of two, with its lift and the menu of the browser', () => {
  fireEvent.pointerDown(inner, finger);
  vi.advanceTimersByTime(500);
  expect(within).toHaveBeenCalledExactlyOnceWith({ x: 40, y: 12 });
  expect(fireEvent.contextMenu(inner)).toBe(false);
  expect(fireEvent.touchEnd(inner)).toBe(false);
  expect(fireEvent.click(inner)).toBe(false);
  expect(around).not.toHaveBeenCalled();
  // Next to it the outer one hears a finger again.
  fireEvent.pointerDown(outer, finger);
  vi.advanceTimersByTime(500);
  expect(around).toHaveBeenCalledOnce();
  expect(within).toHaveBeenCalledOnce();
});

it('marks the element whose menu opened, until the next press there', () => {
  fireEvent.pointerDown(inner, finger);
  expect(inner).toHaveAttribute('data-long-press', '');
  vi.advanceTimersByTime(500);
  fireEvent.pointerUp(inner, finger);
  expect(inner).toHaveAttribute('data-long-press', 'opened');
  expect(outer).toHaveAttribute('data-long-press', '');
  fireEvent.pointerDown(inner, finger);
  expect(inner).toHaveAttribute('data-long-press', '');
});

it('hears nothing in a popup that opened from it, though that is inside it in the page', () => {
  outer.innerHTML = '<div popover="manual"><button>Reply</button></div>';
  fireEvent.pointerDown(outer.querySelector('button')!, finger);
  vi.advanceTimersByTime(500);
  expect(around).not.toHaveBeenCalled();
});

it('ends with its signal, and so does a finger that is resting', () => {
  fireEvent.pointerDown(outer, finger);
  abort.abort();
  vi.advanceTimersByTime(500);
  fireEvent.pointerDown(outer, finger);
  vi.advanceTimersByTime(500);
  expect(around).not.toHaveBeenCalled();
});
