import { createRef } from 'react';
import { fireEvent, render } from '@testing-library/react';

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
