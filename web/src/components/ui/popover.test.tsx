import { useState } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';

import { press } from '@/testing/press';

import { Button, IconButton } from './button';
import { Dialog } from './dialog';
import { Popover } from './popover';

const trigger = () => screen.getByRole('button', { name: 'Audio settings' });
const panel = () => screen.queryByRole('dialog', { name: 'Audio settings' });

function Audio({ children = <input aria-label="Volume" /> }: { children?: Parameters<typeof Popover>[0]['children'] }) {
  return (
    <>
      <Popover label="Audio settings" trigger={(props) => <Button {...props}>Audio settings</Button>}>
        {children}
      </Popover>
      <button>Elsewhere</button>
    </>
  );
}

describe('Popover', () => {
  it('is named, and belongs to its trigger', () => {
    render(<Audio />);
    expect(trigger()).toHaveAttribute('aria-haspopup', 'dialog');
    expect(trigger()).toHaveAttribute('aria-expanded', 'false');
    fireEvent.click(trigger());
    expect(trigger()).toHaveAttribute('aria-expanded', 'true');
    expect(trigger()).toHaveAttribute('aria-controls', panel()!.id);
  });

  it('starts at the first control with the keyboard, and at the panel with the mouse', () => {
    render(<Audio />);
    fireEvent.click(trigger());
    expect(screen.getByLabelText('Volume')).toHaveFocus();
    fireEvent.click(trigger());
    press(trigger());
    expect(panel()).toHaveFocus();
  });

  it('skips a control that is disabled when it starts with the keyboard', () => {
    render(
      <Audio>
        <IconButton icon="refresh" label="Look again" disabled />
        <IconButton icon="mic" label="Test your microphone" />
      </Audio>,
    );
    fireEvent.click(trigger());
    expect(screen.getByRole('button', { name: 'Test your microphone' })).toHaveFocus();
  });

  it('stays open while it is used', () => {
    render(<Audio />);
    press(trigger());
    press(screen.getByLabelText('Volume'));
    fireEvent.keyDown(screen.getByLabelText('Volume'), { key: 'ArrowUp' });
    expect(panel()).toBeVisible();
  });

  it('closes with Esc and gives focus back', () => {
    render(<Audio />);
    fireEvent.click(trigger());
    fireEvent.keyDown(screen.getByLabelText('Volume'), { key: 'Escape' });
    expect(panel()).toBeNull();
    expect(trigger()).toHaveFocus();
  });

  it('goes with its trigger when the page draws itself for another window size a moment later', () => {
    vi.useFakeTimers();
    onTestFinished(() => { vi.useRealTimers(); });
    render(<Audio />);
    press(trigger());
    const box = vi.spyOn(trigger(), 'getBoundingClientRect').mockReturnValue(new DOMRect(300, 200, 40, 30));
    fireEvent(window, new Event('resize'));
    expect(panel()).toHaveStyle({ left: '300px', top: '234px' });
    box.mockReturnValue(new DOMRect(20, 100, 40, 30));
    vi.advanceTimersByTime(20);
    expect(panel()).toHaveStyle({ left: '20px', top: '134px' });
  });

  it('stays open when Esc is for an input method', () => {
    render(<Audio />);
    fireEvent.click(trigger());
    fireEvent.keyDown(screen.getByLabelText('Volume'), { key: 'Escape', isComposing: true });
    fireEvent.keyDown(screen.getByLabelText('Volume'), { key: 'Escape', keyCode: 229 });
    expect(panel()).toBeVisible();
  });

  it('closes when focus or a press goes elsewhere', () => {
    render(<Audio />);
    const elsewhere = screen.getByRole('button', { name: 'Elsewhere' });
    fireEvent.click(trigger());
    fireEvent.focusOut(screen.getByLabelText('Volume'), { relatedTarget: elsewhere });
    expect(panel()).toBeNull();
    fireEvent.click(trigger());
    press(elsewhere);
    expect(panel()).toBeNull();
    expect(elsewhere).toHaveFocus();
  });

  it('still closes with Esc after Shift+Tab leads back to its trigger, and when the focus goes on from there', () => {
    render(<Audio />);
    fireEvent.click(trigger());
    act(() => trigger().focus());
    expect(panel()).toBeVisible();
    fireEvent.keyDown(trigger(), { key: 'Escape' });
    expect(panel()).toBeNull();
    expect(trigger()).toHaveFocus();
    fireEvent.click(trigger());
    act(() => trigger().focus());
    act(() => screen.getByRole('button', { name: 'Elsewhere' }).focus());
    expect(panel()).toBeNull();
  });

  it('gives focus back when its content closes it', () => {
    render(<Audio>{(close) => <button onClick={close}>Done</button>}</Audio>);
    fireEvent.click(trigger());
    fireEvent.click(screen.getByRole('button', { name: 'Done' }));
    expect(panel()).toBeNull();
    expect(trigger()).toHaveFocus();
  });

  it('leaves the shortcuts of the page alone, and keeps the keys of its own controls', () => {
    const shortcut = vi.fn((event: KeyboardEvent) => event.key);
    window.addEventListener('keydown', shortcut);
    render(<Audio />);
    fireEvent.click(trigger());
    for (const key of ['ArrowDown', 'Enter', ' ', 'v']) {
      fireEvent.keyDown(screen.getByLabelText('Volume'), { key });
    }
    window.removeEventListener('keydown', shortcut);
    expect(shortcut.mock.results.map(({ value }) => value as string)).toEqual(['v']);
  });

  it('gives focus back to its trigger after a dialog that was opened from inside', () => {
    function Profile() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <Popover label="Mara" trigger={(props) => <Button {...props}>Mara</Button>}>
            <button onClick={() => setOpen(true)}>Remove from group</button>
          </Popover>
          {open && <Dialog title="Remove Mara?" onClose={() => setOpen(false)} />}
        </>
      );
    }
    render(<Profile />);
    const mara = screen.getByRole('button', { name: 'Mara' });
    fireEvent.click(mara);
    screen.getByRole('button', { name: 'Remove from group' }).focus();
    fireEvent.click(screen.getByRole('button', { name: 'Remove from group' }));
    expect(screen.queryByRole('dialog', { name: 'Mara' })).toBeNull();
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(mara).toHaveFocus();
  });

  it('closes alone when it is open in a dialog', () => {
    const leave = vi.fn();
    render(<Dialog title="Create a room" onClose={leave}><Audio /></Dialog>);
    fireEvent.click(trigger());
    fireEvent.keyDown(screen.getByLabelText('Volume'), { key: 'Escape' });
    expect(panel()).toBeNull();
    expect(leave).not.toHaveBeenCalled();
    fireEvent.keyDown(trigger(), { key: 'Escape' });
    expect(leave).toHaveBeenCalledOnce();
  });
});
