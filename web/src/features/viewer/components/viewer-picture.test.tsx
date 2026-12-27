import { createRef } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';

import type { Framing } from './framing-machine';
import { ViewerPicture } from './viewer-picture';

/** The picture, and what the browser sends for two quick clicks on its middle. */
function clickTwice(pointing: boolean, shiftKey: boolean) {
  const asked = { onFraming: vi.fn(), onPoint: vi.fn(), onFullscreen: vi.fn() };
  const { container } = render(
    <ViewerPicture
      video={createRef()} size={{ width: 1000, height: 500 }} covered={false} framing={{ kind: 'fit' }}
      pointer={{ kind: 'enabled' }} pointing={pointing} {...asked}
    />,
  );
  const video = container.querySelector('video')!;
  Object.entries({ clientWidth: 1000, clientHeight: 500, videoWidth: 1000, videoHeight: 500 })
    .forEach(([name, value]) => Object.defineProperty(video, name, { value }));
  const press = { shiftKey, clientX: 500, clientY: 250 };
  fireEvent.click(video, { ...press, detail: 1 });
  fireEvent.click(video, { ...press, detail: 2 });
  fireEvent.doubleClick(video, { ...press, detail: 2 });
  return asked;
}

describe('two quick clicks on the shared screen', () => {
  it('fill the screen, and undo the zoom of the first one', () => {
    const { onFraming, onPoint, onFullscreen } = clickTwice(false, false);
    expect(onFraming.mock.calls).toEqual([[{ kind: 'pressed' }], [{ kind: 'pressed' }]]);
    expect(onFullscreen).toHaveBeenCalledOnce();
    expect(onPoint).not.toHaveBeenCalled();
  });

  it.each([['the pointer is on', true, false], ['Shift is held', false, true]])('only point twice while %s', (_, pointing, shiftKey) => {
    const { onFraming, onPoint, onFullscreen } = clickTwice(pointing, shiftKey);
    expect(onPoint.mock.calls).toEqual([[0.5, 0.5], [0.5, 0.5]]);
    expect(onFraming).not.toHaveBeenCalled();
    expect(onFullscreen).not.toHaveBeenCalled();
  });
});

describe('keyboard access to the shared screen', () => {
  const actual: Framing = { kind: 'actual', from: 'fit', zoom: 1 };
  function open(framing: Framing, { pointing = false, covered = false } = {}) {
    const video = createRef<HTMLVideoElement>();
    const asked = { onFraming: vi.fn(), onPoint: vi.fn(), onFullscreen: vi.fn() };
    render(
      <ViewerPicture
        video={video} size={{ width: 1000, height: 500 }} covered={covered} framing={framing}
        pointer={{ kind: 'enabled' }} pointing={pointing} {...asked}
      />,
    );
    const picture = screen.getByRole('group', { name: 'Shared screen' });
    Object.entries({ clientWidth: 1000, clientHeight: 500, videoWidth: 1000, videoHeight: 500 })
      .forEach(([name, value]) => Object.defineProperty(video.current!, name, { value }));
    picture.getBoundingClientRect = () => new DOMRect(0, 0, 500, 250);
    picture.scrollBy = vi.fn();
    return { picture, ...asked };
  }
  afterEach(() => vi.unstubAllGlobals());

  it.each(['Enter', ' '])('zooms with %s without repeating or taking browser shortcuts', (key) => {
    const { picture, onFraming, onPoint } = open({ kind: 'fit' });
    expect(picture).toHaveAccessibleDescription(/Enter to zoom/);
    fireEvent.keyDown(picture, { key, ctrlKey: true });
    fireEvent.keyDown(picture, { key, repeat: true });
    expect(onFraming).not.toHaveBeenCalled();
    fireEvent.keyDown(picture, { key });
    expect(onFraming.mock.calls).toEqual([[{ kind: 'pressed' }]]);
    expect(onPoint).not.toHaveBeenCalled();
  });

  it.each([false, true])('points at the middle of the visible area with the pointer set to %s', (pointing) => {
    const { picture, onPoint, onFraming } = open(actual, { pointing });
    fireEvent.keyDown(picture, { key: 'Enter', shiftKey: !pointing });
    expect(onPoint).toHaveBeenCalledWith(0.25, 0.25);
    expect(onFraming).not.toHaveBeenCalled();
  });

  it('does not point, pan or zoom a covered picture', () => {
    const { picture, onPoint, onFraming } = open(actual, { covered: true });
    fireEvent.keyDown(picture, { key: 'Enter', shiftKey: true });
    fireEvent.keyDown(picture, { key: 'Enter' });
    fireEvent.keyDown(picture, { key: 'ArrowUp' });
    expect(picture.scrollBy).not.toHaveBeenCalled();
    expect(onPoint).not.toHaveBeenCalled();
    expect(onFraming).not.toHaveBeenCalled();
  });

  it('moves without animation when the viewer asks for less motion', () => {
    vi.stubGlobal('matchMedia', (query: string) => ({ matches: query === '(prefers-reduced-motion: reduce)' }));
    const { picture } = open(actual);
    fireEvent.keyDown(picture, { key: 'ArrowRight' });
    expect(picture.scrollBy).toHaveBeenCalledWith({ top: 0, left: 48, behavior: 'instant' });
  });
});
