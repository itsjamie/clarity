import { fireEvent } from '@testing-library/react';
import { whenSlow } from './when-slow';

let list: HTMLElement;
const begun = vi.fn();
/** The list moves, and says so a frame later. */
const scroll = (by: number, ms = 16) => {
  vi.advanceTimersByTime(ms);
  list.scrollTop += by;
  fireEvent.scroll(list);
};

beforeEach(() => {
  vi.useFakeTimers();
  begun.mockReset();
  list = document.createElement('div');
  document.body.append(list);
});
afterEach(() => {
  vi.runAllTimers();
  vi.useRealTimers();
});

it('begins at once while a list stands still or goes at the speed of a reader', () => {
  whenSlow(begun);
  expect(begun).toHaveBeenCalledTimes(1);
  for (let frame = 0; frame < 5; frame++) scroll(30);
  whenSlow(begun);
  expect(begun).toHaveBeenCalledTimes(2);
});

it('waits while a list flies, until it is slow again', () => {
  for (let frame = 0; frame < 5; frame++) scroll(60);
  whenSlow(begun);
  scroll(60);
  expect(begun).not.toHaveBeenCalled();
  scroll(20);
  expect(begun).toHaveBeenCalledTimes(1);
});

it('begins when a flight ends at the edge, with no slow part', () => {
  scroll(200);
  scroll(200);
  whenSlow(begun);
  vi.advanceTimersByTime(99);
  expect(begun).not.toHaveBeenCalled();
  vi.advanceTimersByTime(1);
  expect(begun).toHaveBeenCalledTimes(1);
});

it('does not take a single leap for a flight', () => {
  scroll(30);
  scroll(5000, 1000);
  whenSlow(begun);
  expect(begun).toHaveBeenCalledTimes(1);
});

it('does nothing for what is gone by then', () => {
  scroll(200);
  scroll(200);
  whenSlow(begun)();
  vi.runAllTimers();
  expect(begun).not.toHaveBeenCalled();
});
