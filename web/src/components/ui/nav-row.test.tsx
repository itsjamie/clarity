import type { ComponentProps } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { createMemoryRouter, MemoryRouter, RouterProvider } from 'react-router-dom';

import { point, press } from '@/testing/press';

import { Avatar } from './avatar';
import { Badge } from './badge';
import { IconButton } from './button';
import { MenuItem } from './menu';
import { NavRow, NavSection } from './nav-row';
import { Popover } from './popover';
import { StatusIcon } from './status-icon';

const open = vi.fn();
afterEach(() => vi.clearAllMocks());

const show = (props: ComponentProps<typeof NavRow>) =>
  render(<MemoryRouter><NavRow {...props} /></MemoryRouter>);

describe('NavRow', () => {
  it('is a link to a place, and says when it is the current one', () => {
    show({ label: 'Friends', icon: 'people', to: '/friends', selected: true });
    const link = screen.getByRole('link', { name: 'Friends' });
    expect(link).toHaveAttribute('href', '/friends');
    expect(link).toHaveAttribute('aria-current', 'page');
  });

  it('can take the place of this page in the history', () => {
    const router = createMemoryRouter([{ path: '*', element: <NavRow label="Profile" to="/settings/profile" replace /> }],
      { initialEntries: ['/', '/settings/voice'] });
    render(<RouterProvider router={router} />);
    fireEvent.click(screen.getByRole('link', { name: 'Profile' }));
    expect(router.state.historyAction).toBe('REPLACE');
  });

  it('opens a popover of its own', () => {
    render(
      <MemoryRouter>
        <Popover label="Mara" trigger={(popup) => <NavRow label="Mara" popup={popup} />}>Card</Popover>
      </MemoryRouter>,
    );
    const row = screen.getByRole('button', { name: 'Mara' });
    expect(row).toHaveAttribute('aria-expanded', 'false');
    press(row);
    expect(screen.getByRole('dialog', { name: 'Mara' })).toBeVisible();
    expect(row).toHaveAttribute('aria-expanded', 'true');
  });

  it('says what a state means on hover, and still takes the press', () => {
    vi.useFakeTimers();
    show({ label: 'Rowan', onClick: open, status: <><StatusIcon icon="crown" label="Owner" /><button>Join</button></> });
    const state = screen.getByText('Owner').parentElement!;
    point(state);
    act(() => { vi.runAllTimers(); });
    vi.useRealTimers();
    expect(screen.getByRole('tooltip')).toHaveTextContent('Owner');
    press(state);
    expect(open).toHaveBeenCalledOnce();
    // A button of the row has its own press.
    press(screen.getByRole('button', { name: 'Join' }));
    expect(open).toHaveBeenCalledOnce();
  });

  it('is a button when it does something else', () => {
    show({ label: 'general', icon: 'hash', onClick: open, selected: true });
    const row = screen.getByRole('button', { name: 'general' });
    expect(row).toHaveAttribute('aria-current', 'true');
    fireEvent.click(row);
    expect(open).toHaveBeenCalledOnce();
  });

  it('only shows when there is nothing to do', () => {
    show({ label: 'Mara', avatar: <Avatar name="Mara" size={20} />, indent: true });
    expect(screen.getByText('Mara')).toBeVisible();
    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.queryByRole('link')).toBeNull();
  });

  it('keeps its name, and describes what stands around it in the order it is seen', () => {
    show({
      label: 'Mara',
      avatar: <Avatar name="Mara" size={24} presence="online" />,
      caption: 'In your group',
      status: <StatusIcon icon="mic-off" label="Muted" />,
      badge: <Badge kind="mention" count={2} />,
      unread: true,
      onClick: open,
    });
    expect(screen.getByRole('button', { name: 'Mara' }))
      .toHaveAccessibleDescription('Online In your group Muted 2 mentions');
  });

  it('says that something is unread when no badge does', () => {
    show({ label: 'general', icon: 'hash', unread: true, onClick: open });
    expect(screen.getByRole('button', { name: 'general' })).toHaveAccessibleDescription('Unread');
  });

  it('keeps its actions apart from the row', () => {
    const pin = vi.fn();
    show({
      label: 'Mara', onClick: open,
      actions: <IconButton icon="star" size="sm" label="Pin Mara" onClick={pin} />,
    });
    fireEvent.click(screen.getByRole('button', { name: 'Pin Mara' }));
    expect(pin).toHaveBeenCalledOnce();
    expect(open).not.toHaveBeenCalled();
  });

  it('opens one menu from its button and from a right click anywhere on it', () => {
    const copy = vi.fn();
    show({ label: 'Mara', onClick: open, menu: <MenuItem onSelect={copy}>Copy friend code</MenuItem> });
    fireEvent.click(screen.getByRole('button', { name: 'Options for Mara' }));
    expect(screen.getByRole('menu', { name: 'Options for Mara' })).toBeVisible();
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });

    press(screen.getByRole('button', { name: 'Mara' }), { button: 2 });
    fireEvent.click(screen.getByRole('menuitem', { name: 'Copy friend code' }));
    expect(copy).toHaveBeenCalledOnce();
    expect(open).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: 'Mara' })).toHaveFocus();
  });
});

describe('NavSection', () => {
  it('groups its rows under a heading, with a button for more of them', () => {
    render(
      <NavSection title="Text channels" action={<IconButton icon="plus" size="sm" label="Add a channel" />}>
        <NavRow label="general" onClick={open} />
      </NavSection>,
    );
    expect(screen.getByRole('group', { name: 'Text channels' }))
      .toContainElement(screen.getByRole('button', { name: 'general' }));
    expect(screen.getByRole('heading', { name: 'Text channels' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Add a channel' })).toBeVisible();
  });

  it('says why it is empty', () => {
    render(<NavSection title="Direct messages" note="Start one from a friend or group member." />);
    expect(screen.getByRole('group', { name: 'Direct messages' }))
      .toHaveTextContent('Start one from a friend or group member.');
  });
});
