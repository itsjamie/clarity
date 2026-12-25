import { fireEvent, render, screen } from '@testing-library/react';

import { Slider } from './slider';

const percent = (value: number) => `${value}%`;

describe('Slider', () => {
  it('has a name, and reads its value the way it is shown', () => {
    render(<Slider label="Volume" value={120} max={200} format={percent} onChange={() => {}} />);
    const slider = screen.getByRole('slider', { name: 'Volume' });
    expect(slider).toHaveValue('120');
    expect(slider).toHaveAttribute('aria-valuetext', '120%');
    expect(screen.getByText('120%')).toBeVisible();
  });

  it('keeps its name when the label is hidden', () => {
    render(<Slider label="Volume" hideLabel value={50} onChange={() => {}} />);
    expect(screen.getByRole('slider', { name: 'Volume' })).toBeVisible();
    expect(screen.queryByText('Volume')).toBeNull();
  });

  it('reports a number', () => {
    const change = vi.fn();
    render(<Slider label="Volume" value={50} step={5} onChange={change} />);
    fireEvent.change(screen.getByRole('slider'), { target: { value: '75' } });
    expect(change).toHaveBeenCalledExactlyOnceWith(75);
  });

  it('goes further with an arrow key where one step is too small to see', () => {
    const change = vi.fn();
    render(<Slider label="Position" value={12} max={20} step={0.1} keyStep={5} onChange={change} />);
    const slider = screen.getByRole('slider');
    fireEvent.keyDown(slider, { key: 'ArrowRight' });
    expect(change).toHaveBeenLastCalledWith(17);
    fireEvent.keyDown(slider, { key: 'ArrowDown' });
    expect(change).toHaveBeenLastCalledWith(7);
    // The browser has the other keys.
    expect(fireEvent.keyDown(slider, { key: 'End' })).toBe(true);
    expect(change).toHaveBeenCalledTimes(2);
  });

  describe('under a finger', () => {
    /** From 100 to 320 on the screen, with a thumb of 20 that stays inside. */
    function touchable(menu?: string) {
      const change = vi.fn();
      render(<div data-long-press={menu}><Slider label="Volume" value={50} onChange={change} /></div>);
      const slider = screen.getByRole<HTMLInputElement>('slider');
      slider.style.setProperty('--thumb', '20px');
      vi.spyOn(slider, 'getBoundingClientRect').mockReturnValue(new DOMRect(100, 0, 220, 44));
      const at = (clientX: number, clientY = 20) => ({ pointerType: 'touch', isPrimary: true, clientX, clientY });
      return {
        change, slider, at,
        touch: (x: number) => {
          fireEvent.pointerDown(slider, at(x));
          // The browser moves it at once.
          fireEvent.change(slider, { target: { value: '99' } });
        },
      };
    }

    it('stays where it is when the finger scrolls the page', () => {
      const { change, slider, at, touch } = touchable();
      touch(150);
      fireEvent.pointerMove(slider, at(154, 60));
      fireEvent.pointerCancel(slider, at(154, 60));
      expect(change).not.toHaveBeenCalled();
      expect(slider).toHaveValue('50');
    });

    it('goes to where the finger taps, once it lifts', () => {
      const { change, slider, at, touch } = touchable();
      for (const [x, value] of [[160, 25], [102, 0], [318, 100]] as const) {
        change.mockClear();
        touch(x);
        expect(change).not.toHaveBeenCalled();
        fireEvent.pointerUp(slider, at(x));
        expect(change).toHaveBeenCalledExactlyOnceWith(value);
      }
    });

    it('follows a finger that goes along it', () => {
      const { change, slider, at, touch } = touchable();
      touch(210);
      for (const x of [230, 260, 400]) fireEvent.pointerMove(slider, at(x, 24));
      fireEvent.pointerUp(slider, at(400, 24));
      expect(change.mock.calls).toEqual([[60], [75], [100]]);
    });

    it('stays where it is when the finger opened the menu of what it is in', () => {
      const { change, slider, at, touch } = touchable('opened');
      touch(150);
      fireEvent.pointerMove(slider, at(190));
      fireEvent.pointerUp(slider, at(190));
      expect(change).not.toHaveBeenCalled();
    });

    it('listens to the browser again when a mouse or a key moves it', () => {
      const { change, slider, at, touch } = touchable();
      touch(150);
      fireEvent.pointerCancel(slider, at(150));
      fireEvent.change(slider, { target: { value: '51' } });
      expect(change).toHaveBeenLastCalledWith(51);
      touch(150);
      fireEvent.pointerDown(slider, { ...at(150), pointerType: 'mouse' });
      fireEvent.change(slider, { target: { value: '30' } });
      expect(change).toHaveBeenLastCalledWith(30);
    });
  });

  it('fills its track up to the value, and never past the ends', () => {
    const filled = () => screen.getByRole('slider').style.getPropertyValue('--ui-filled');
    const { rerender } = render(<Slider label="Volume" value={50} max={200} onChange={() => {}} />);
    expect(filled()).toBe('0.25');
    rerender(<Slider label="Volume" value={250} max={200} onChange={() => {}} />);
    expect(filled()).toBe('1');
  });

  it('can be disabled, also for a finger', () => {
    const change = vi.fn();
    render(<Slider label="Volume" value={50} disabled onChange={change} />);
    const slider = screen.getByRole('slider');
    expect(slider).toBeDisabled();
    fireEvent.pointerDown(slider, { pointerType: 'touch', isPrimary: true });
    fireEvent.pointerUp(slider, { pointerType: 'touch', isPrimary: true });
    expect(change).not.toHaveBeenCalled();
  });
});
