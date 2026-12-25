import { fireEvent } from '@testing-library/react';

/** jsdom plays nothing. This does what the page asks of a video or a sound, and
 * tells the page about it a moment later, until the end of the test. Returns
 * which files are open for that. */
export function allowPlaying() {
  const { prototype } = HTMLMediaElement;
  const running = new WeakSet<HTMLMediaElement>();
  const tell = (element: HTMLMediaElement, type: 'play' | 'pause') => queueMicrotask(() => fireEvent[type](element));
  vi.spyOn(prototype, 'paused', 'get').mockImplementation(function (this: HTMLMediaElement) { return !running.has(this); });
  vi.spyOn(prototype, 'play').mockImplementation(function (this: HTMLMediaElement) {
    running.add(this);
    tell(this, 'play');
    return Promise.resolve();
  });
  vi.spyOn(prototype, 'pause').mockImplementation(function (this: HTMLMediaElement) { if (running.delete(this)) tell(this, 'pause'); });
  vi.spyOn(prototype, 'load').mockImplementation(function (this: HTMLMediaElement) { running.delete(this); });
  const open = new Map<string, Blob | MediaSource>();
  let last = 0;
  Object.assign(URL, {
    createObjectURL: (file: Blob | MediaSource) => {
      const address = 'blob:' + ++last;
      open.set(address, file);
      return address;
    },
    revokeObjectURL: (address: string) => { open.delete(address); },
  });
  onTestFinished(() => {
    vi.restoreAllMocks();
    Reflect.deleteProperty(URL, 'createObjectURL');
    Reflect.deleteProperty(URL, 'revokeObjectURL');
  });
  return open;
}
