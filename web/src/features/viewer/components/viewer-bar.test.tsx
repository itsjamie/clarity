import { fireEvent, render, screen } from '@testing-library/react';
import { useReducer } from 'react';

import { stubWindow } from '@/testing/window';

import { FIT, framingTransition } from './framing-machine';
import { PictureControls } from './viewer-bar';
import type { ViewerSound } from './viewer-sound-machine';

function Bar({ sound }: { sound: ViewerSound }) {
  const [framing, onFraming] = useReducer(framingTransition, FIT);
  return (
    <PictureControls
      sound={sound}
      onSound={vi.fn()}
      framing={framing}
      onFraming={onFraming}
      pointing={false}
      onPointing={vi.fn()}
    />
  );
}

describe('the controls under a shared picture', () => {
  beforeEach(() => stubWindow({ width: 1400 }));
  afterEach(() => vi.unstubAllGlobals());

  it('shows the size that is chosen', () => {
    render(<Bar sound={{ kind: 'on', volume: 70 }} />);
    const size = screen.getByRole('button', { name: 'Picture size: Fit' });
    expect(size).toHaveTextContent(/^Fit$/u);
    fireEvent.click(size);
    fireEvent.click(screen.getByRole('radio', { name: 'Actual size' }));
    expect(size).toHaveTextContent(/^Actual size$/u);
    fireEvent.change(screen.getByRole('slider', { name: 'Zoom' }), { target: { value: '150' } });
    expect(size).toHaveAccessibleName('Picture size: 150%');
    fireEvent.click(screen.getByRole('radio', { name: 'Fill' }));
    expect(size).toHaveTextContent(/^Fill$/u);
    expect(screen.queryByRole('slider', { name: 'Zoom' })).toBeNull();
  });

  it('names the click and the keys that do the same, but none to a finger', () => {
    const { unmount } = render(<Bar sound={{ kind: 'on', volume: 70 }} />);
    const pointer = () => screen.getByRole('button', { name: 'Pointer' }).getAttribute('aria-description');
    const hints = () => {
      fireEvent.click(screen.getByRole('button', { name: /^Picture size/u }));
      return ['Fit', 'Fill', 'Actual size'].map((name) => {
        fireEvent.click(screen.getByRole('radio', { name }));
        return document.querySelector('.room-note')!.textContent;
      });
    };
    expect(pointer()).toBe('Click or draw to show something to everyone. Holding Shift does the same.');
    for (const hint of hints()) expect(hint).toMatch(/Click the screen.*press F/u);
    unmount();
    stubWindow({ width: 1400, touch: true });
    render(<Bar sound={{ kind: 'on', volume: 70 }} />);
    expect(pointer()).toBe('Tap or draw to show something to everyone.');
    for (const hint of hints()) expect(hint).not.toMatch(/Click|press F|Shift/u);
  });

  it('offers the sound the browser held back, and no volume before that', () => {
    render(<Bar sound={{ kind: 'blocked', volume: 70 }} />);
    expect(screen.getByRole('button', { name: 'Turn on sound' })).toBeInTheDocument();
    expect(screen.queryByRole('slider', { name: 'Volume' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Mute' })).toBeNull();
  });
});
