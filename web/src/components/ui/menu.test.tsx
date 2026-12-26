import { useRef, useState } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';

import { press } from '@/testing/press';

import { Button, IconButton } from './button';
import { Dialog } from './dialog';
import { Menu, MenuGroup, MenuItem, MenuRow, MenuSeparator } from './menu';
import { Popover } from './popover';

const pick = vi.fn<(item: string) => void>();
const pressRow = vi.fn();

afterEach(() => {
  vi.useRealTimers();
  vi.clearAllMocks();
});

/** A message with a menu, as a history shows it. */
function Message() {
  const row = useRef<HTMLDivElement>(null);
  return (
    <>
      <div ref={row} data-testid="message" onClick={pressRow}>
        <Menu contextFor={row} trigger={(props) => <Button {...props}>More</Button>}>
          <MenuItem icon="copy" shortcut="Ctrl C" onSelect={() => pick('copy')}>Copy text</MenuItem>
          <MenuItem icon="pencil" disabled onSelect={() => pick('edit')}>Edit</MenuItem>
          <MenuItem icon="reply" onSelect={() => pick('reply')}>Reply</MenuItem>
          <MenuSeparator />
          <MenuItem icon="trash" danger onSelect={() => pick('delete')}>Delete</MenuItem>
        </Menu>
      </div>
      <button>Elsewhere</button>
    </>
  );
}

const trigger = () => screen.getByRole('button', { name: 'More' });
const item = (name: string) => screen.getByRole('menuitem', { name });
const type = (key: string) => fireEvent.keyDown(document.activeElement!, { key });
/** Enter and Space on a button arrive as a click without a count. */
const openWithKeyboard = () => {
  trigger().focus();
  fireEvent.click(trigger());
};

describe('Menu', () => {
  it('belongs to its trigger, and says whether it is open', () => {
    render(<Message />);
    expect(trigger()).toHaveAttribute('aria-haspopup', 'menu');
    expect(trigger()).toHaveAttribute('aria-expanded', 'false');
    openWithKeyboard();
    const menu = screen.getByRole('menu', { name: 'More' });
    expect(trigger()).toHaveAttribute('aria-expanded', 'true');
    expect(trigger()).toHaveAttribute('aria-controls', menu.id);
  });

  it('stays closed while its trigger is disabled', () => {
    render(
      <Menu trigger={(props) => <IconButton {...props} icon="more" label="More" disabled />}>
        <MenuItem onSelect={() => {}}>Copy text</MenuItem>
      </Menu>,
    );
    openWithKeyboard();
    type('ArrowDown');
    expect(trigger()).toHaveFocus();
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it('starts at the first item with Enter or the down arrow, and at the last with the up arrow', () => {
    render(<Message />);
    openWithKeyboard();
    expect(item('Copy text')).toHaveFocus();
    type('Escape');
    type('ArrowDown');
    expect(item('Copy text')).toHaveFocus();
    type('Escape');
    type('ArrowUp');
    expect(item('Delete')).toHaveFocus();
  });

  it('highlights nothing when opened with the mouse, until a key or the pointer picks an item', () => {
    render(<Message />);
    press(trigger());
    expect(screen.getByRole('menu')).toHaveFocus();
    type('ArrowDown');
    expect(item('Copy text')).toHaveFocus();
    fireEvent.pointerMove(item('Reply'), { pointerType: 'mouse' });
    expect(item('Reply')).toHaveFocus();
    fireEvent.pointerLeave(item('Reply'), { pointerType: 'mouse' });
    expect(screen.getByRole('menu')).toHaveFocus();
  });

  it('moves with the arrows, Home, End and typing', () => {
    render(<Message />);
    openWithKeyboard();
    type('ArrowDown');
    expect(item('Edit')).toHaveFocus();
    type('End');
    expect(item('Delete')).toHaveFocus();
    type('ArrowDown');
    expect(item('Copy text')).toHaveFocus();
    type('r');
    expect(item('Reply')).toHaveFocus();
    type('Home');
    expect(item('Copy text')).toHaveFocus();
  });

  it('starts a new word each time it opens, however quickly that is', () => {
    render(<Message />);
    openWithKeyboard();
    type('d');
    expect(item('Delete')).toHaveFocus();
    type('Escape');
    openWithKeyboard();
    type('r');
    expect(item('Reply')).toHaveFocus();
  });

  it('has symbols side by side that are named, and that the side arrows move between', () => {
    render(
      <Menu trigger={(props) => <Button {...props}>More</Button>}>
        <MenuRow label="Reactions">
          <MenuItem label="like" checked={false} onSelect={() => pick('like')}>👍</MenuItem>
          <MenuItem label="love" checked onSelect={() => pick('love')}>❤️</MenuItem>
        </MenuRow>
        <MenuItem onSelect={() => pick('reply')}>Reply</MenuItem>
      </Menu>,
    );
    openWithKeyboard();
    const option = (name: string) => screen.getByRole('menuitemcheckbox', { name });
    expect(screen.getByRole('group', { name: 'Reactions' })).toContainElement(option('love'));
    expect(option('like')).toHaveFocus();
    expect(screen.getByRole('tooltip')).toHaveTextContent('like');
    type('ArrowRight');
    expect(option('love')).toHaveFocus();
    type('ArrowDown');
    expect(item('Reply')).toHaveFocus();
    type('ArrowUp');
    expect(option('like')).toHaveFocus();
    type('l');
    expect(option('love')).toHaveFocus();
    fireEvent.click(option('love'));
    expect(pick).toHaveBeenCalledExactlyOnceWith('love');
  });

  it('gives focus back before it acts, and closes', () => {
    render(<Message />);
    openWithKeyboard();
    pick.mockImplementationOnce(() => expect(trigger()).toHaveFocus());
    fireEvent.click(item('Copy text'));
    expect(pick).toHaveBeenCalledExactlyOnceWith('copy');
    expect(screen.queryByRole('menu')).toBeNull();
    expect(trigger()).toHaveFocus();
  });

  it('leaves the second press of someone who presses twice to nobody', () => {
    render(<Message />);
    press(trigger());
    const at = { detail: 1, clientX: 40, clientY: 40 };
    fireEvent.click(item('Copy text'), at);
    // What lay below the menu is there now.
    fireEvent.click(trigger(), at);
    expect(screen.queryByRole('menu')).toBeNull();
    press(trigger());
    expect(screen.getByRole('menu')).toBeVisible();
  });

  it('keeps a disabled item in reach, so it can be read, but does not run it', () => {
    render(<Message />);
    openWithKeyboard();
    type('e');
    expect(item('Edit')).toHaveFocus();
    expect(item('Edit')).toHaveAttribute('aria-disabled', 'true');
    fireEvent.click(item('Edit'));
    expect(pick).not.toHaveBeenCalled();
    expect(screen.getByRole('menu')).toBeVisible();
  });

  it('says beside an item why it is disabled', () => {
    render(<Menu trigger={(props) => <Button {...props}>More</Button>}>
      <MenuItem disabled note="needs a shared group" onSelect={vi.fn()}>Message</MenuItem>
    </Menu>);
    press(screen.getByRole('button', { name: 'More' }));
    expect(screen.getByRole('menuitem')).toHaveAccessibleName('Message needs a shared group');
  });

  it('closes with Esc and gives focus back', () => {
    render(<Message />);
    openWithKeyboard();
    type('Escape');
    expect(screen.queryByRole('menu')).toBeNull();
    expect(trigger()).toHaveFocus();
  });

  it('is all that Esc closes, even after the focused item went away', () => {
    const page = vi.fn();
    window.addEventListener('keydown', page);
    render(<Message />);
    openWithKeyboard();
    (document.activeElement as HTMLElement).blur();
    fireEvent.keyDown(document.body, { key: 'Escape' });
    window.removeEventListener('keydown', page);
    expect(screen.queryByRole('menu')).toBeNull();
    expect(page).not.toHaveBeenCalled();
  });

  it('closes with Tab, which then goes on from the trigger', () => {
    render(<Message />);
    openWithKeyboard();
    // Not prevented, so the browser moves on from where focus is now.
    expect(type('Tab')).toBe(true);
    expect(screen.queryByRole('menu')).toBeNull();
    expect(trigger()).toHaveFocus();
  });

  it('closes when its trigger is pressed again', () => {
    render(<Message />);
    press(trigger());
    press(trigger());
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it('closes on a press elsewhere, and lets focus go there', () => {
    render(<Message />);
    press(trigger());
    press(screen.getByRole('button', { name: 'Elsewhere' }));
    expect(screen.queryByRole('menu')).toBeNull();
    expect(screen.getByRole('button', { name: 'Elsewhere' })).toHaveFocus();
  });

  it('keeps its clicks and letters from what is around it', () => {
    const shortcut = vi.fn();
    window.addEventListener('keydown', shortcut);
    render(<Message />);
    openWithKeyboard();
    pressRow.mockClear();
    shortcut.mockClear();
    type('m');
    type('ArrowDown');
    fireEvent.click(item('Reply'));
    window.removeEventListener('keydown', shortcut);
    expect(shortcut).not.toHaveBeenCalled();
    expect(pressRow).not.toHaveBeenCalled();
  });

  it('tells the shortcut of an item without adding it to the name', () => {
    render(<Message />);
    openWithKeyboard();
    expect(item('Copy text')).toHaveAttribute('aria-keyshortcuts', 'Control+C');
  });

  it('gives focus back to its trigger after a dialog that an item opened', () => {
    function Rename() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <Menu trigger={(props) => <Button {...props}>More</Button>}>
            <MenuItem onSelect={() => setOpen(true)}>Rename</MenuItem>
          </Menu>
          {open && <Dialog title="Rename the channel" onClose={() => setOpen(false)}><input /></Dialog>}
        </>
      );
    }
    render(<Rename />);
    openWithKeyboard();
    fireEvent.click(item('Rename'));
    expect(screen.queryByRole('menu')).toBeNull();
    expect(screen.getByRole('textbox')).toHaveFocus();
    type('Escape');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(trigger()).toHaveFocus();
  });
});

describe('Menu as a context menu', () => {
  const message = () => screen.getByTestId('message');
  const finger = { pointerType: 'touch', isPrimary: true, clientX: 40, clientY: 12 };

  it('opens on a right click in place of the browser’s own, and gives focus back', () => {
    render(<Message />);
    trigger().focus();
    // The browser's own menu was prevented.
    expect(fireEvent.contextMenu(message(), { button: 2, clientX: 40, clientY: 12 })).toBe(false);
    const menu = screen.getByRole('menu');
    expect(menu).toHaveFocus();
    expect(menu).toHaveStyle({ left: '40px', top: '12px' });
    type('Escape');
    expect(trigger()).toHaveFocus();
  });

  it('leaves a link inside to the menu of the browser', () => {
    const over = { current: document.createElement('div') };
    over.current.innerHTML = '<a href="https://example.com/">example.com</a><p>Words</p>';
    document.body.append(over.current);
    render(<Menu contextFor={over} trigger={(props) => <Button {...props}>More</Button>}><MenuItem onSelect={pressRow}>Reply</MenuItem></Menu>);
    expect(fireEvent.contextMenu(over.current.querySelector('a')!, { button: 2 })).toBe(true);
    expect(screen.queryByRole('menu')).toBeNull();
    expect(fireEvent.contextMenu(over.current.querySelector('p')!, { button: 2 })).toBe(false);
    expect(screen.getByRole('menu')).toBeInTheDocument();
    over.current.remove();
  });

  it('opens at the first item with the Menu key', () => {
    render(<Message />);
    trigger().focus();
    fireEvent.contextMenu(trigger(), { button: 0 });
    expect(item('Copy text')).toHaveFocus();
  });

  it('moves to a second right click', () => {
    render(<Message />);
    press(message(), { button: 2 });
    fireEvent.contextMenu(message(), { button: 2, clientX: 90, clientY: 30 });
    expect(screen.getByRole('menu')).toHaveStyle({ left: '90px', top: '30px' });
  });

  it('opens inside a popover too, and stays put on a right click over itself', () => {
    render(
      <Popover label="People" trigger={(props) => <Button {...props}>People</Button>}>
        <Message />
      </Popover>,
    );
    press(screen.getByRole('button', { name: 'People' }));
    fireEvent.contextMenu(message(), { button: 2, clientX: 40, clientY: 12 });
    fireEvent.contextMenu(item('Reply'), { button: 2, clientX: 90, clientY: 30 });
    expect(screen.getByRole('menu')).toHaveStyle({ left: '40px', top: '12px' });
    type('Escape');
    expect(screen.queryByRole('menu')).toBeNull();
    expect(screen.getByRole('dialog', { name: 'People' })).toBeVisible();
  });

  it('opens on a long press, and the lift that ends it does nothing', () => {
    vi.useFakeTimers();
    render(<Message />);
    fireEvent.pointerDown(message(), finger);
    act(() => { vi.advanceTimersByTime(499); });
    expect(screen.queryByRole('menu')).toBeNull();
    act(() => { vi.advanceTimersByTime(1); });
    expect(screen.getByRole('menu')).toBeVisible();
    fireEvent.pointerUp(message(), finger);
    // Prevented, so the browser moves no focus out of the menu, which would close it.
    expect(fireEvent.touchEnd(message())).toBe(false);
    fireEvent.click(message(), { detail: 1 });
    expect(pressRow).not.toHaveBeenCalled();
    expect(screen.getByRole('menu')).toBeVisible();
  });

  it('leaves a tap and a scroll alone', () => {
    vi.useFakeTimers();
    render(<Message />);
    fireEvent.pointerDown(message(), finger);
    fireEvent.pointerUp(message(), finger);
    expect(fireEvent.touchEnd(message())).toBe(true);
    fireEvent.click(message(), { detail: 1 });
    fireEvent.pointerDown(message(), finger);
    fireEvent.pointerMove(message(), { ...finger, clientY: 60 });
    act(() => { vi.advanceTimersByTime(1_000); });
    expect(pressRow).toHaveBeenCalledOnce();
    expect(screen.queryByRole('menu')).toBeNull();
  });
});

describe('MenuItem', () => {
  function Notifications({ mode }: { mode: 'all' | 'mentions' }) {
    return (
      <Menu trigger={(props) => <Button {...props}>Notifications</Button>}>
        <MenuGroup label="Notify me about" exclusive>
          <MenuItem checked={mode === 'all'} onSelect={() => pick('all')}>All messages</MenuItem>
          <MenuItem checked={mode === 'mentions'} onSelect={() => pick('mentions')}>Mentions only</MenuItem>
        </MenuGroup>
        <MenuItem checked onSelect={() => pick('sound')}>Play a sound</MenuItem>
      </Menu>
    );
  }

  it('is one of several in an exclusive group, and on or off elsewhere', () => {
    render(<Notifications mode="mentions" />);
    fireEvent.click(screen.getByRole('button', { name: 'Notifications' }));
    expect(screen.getByRole('group', { name: 'Notify me about' })).toBeVisible();
    expect(screen.getByRole('menuitemradio', { name: 'All messages' })).not.toBeChecked();
    expect(screen.getByRole('menuitemradio', { name: 'Mentions only' })).toBeChecked();
    expect(screen.getByRole('menuitemcheckbox', { name: 'Play a sound' })).toBeChecked();
    fireEvent.click(screen.getByRole('menuitemradio', { name: 'All messages' }));
    expect(pick).toHaveBeenCalledExactlyOnceWith('all');
  });
});
