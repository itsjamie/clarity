import { videoTransition, type VideoEvent, type VideoState } from './video-machine';

const ticket = Symbol(), file = new Blob(['video']);
const still: VideoState = { kind: 'still' }, loading: VideoState = { kind: 'loading', ticket }, open: VideoState = { kind: 'open', file };
const foreign: VideoState = { kind: 'foreign', file }, failed: VideoState = { kind: 'failed', error: 'Gone.' };
const all = [still, loading, open, foreign, failed];
const after = (state: VideoState, ...events: VideoEvent[]) => events.reduce(videoTransition, state);

it('loads on a press, and again after a failure', () => {
  expect(after(still, { kind: 'press', ticket })).toEqual(loading);
  expect(after(failed, { kind: 'press', ticket })).toEqual(loading);
  for (const state of [loading, open, foreign]) expect(after(state, { kind: 'press', ticket: Symbol() })).toBe(state);
});

it('opens with the file, or says why there is none', () => {
  expect(after(loading, { kind: 'loaded', ticket, file })).toEqual(open);
  expect(after(loading, { kind: 'failed', ticket, error: 'Gone.' })).toEqual(failed);
});

it('takes nothing for an earlier press', () => {
  const old = Symbol();
  for (const state of all) {
    expect(after(state, { kind: 'loaded', ticket: old, file: new Blob() })).toBe(state);
    expect(after(state, { kind: 'failed', ticket: old, error: 'Late.' })).toBe(state);
  }
  // It was canceled, and pressed once more.
  const again = after(loading, { kind: 'leave' }, { kind: 'press', ticket: old });
  expect(after(again, { kind: 'loaded', ticket, file })).toBe(again);
});

it('keeps the file of a video that cannot play here', () => {
  expect(after(open, { kind: 'foreign' })).toEqual(foreign);
  for (const state of [still, loading, foreign, failed]) expect(after(state, { kind: 'foreign' })).toBe(state);
});

it('gives the file back, and keeps an error in sight', () => {
  for (const state of [still, loading, open, foreign]) expect(after(state, { kind: 'leave' })).toEqual(still);
  expect(after(failed, { kind: 'leave' })).toBe(failed);
});
