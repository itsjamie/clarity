import { createRef } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';

import { applyKitStyles } from '@/testing/kit-styles';
import { point, press } from '@/testing/press';

import { Button, IconButton } from './button';
import { moveFocusQuietly } from './focus';
import { Tooltip } from './tooltip';

const mouse = { pointerType: 'mouse' };
const finger = { pointerType: 'touch', isPrimary: true };
const hint = () => screen.queryByRole('tooltip');
const wait = (ms: number) => act(() => { vi.advanceTimersByTime(ms); });
const button = (name: string) => screen.getByRole('button', { name });

beforeEach(() => {
  vi.useFakeTimers();
  // Long after the hint of the test before, which would make the next one show at once.
  vi.advanceTimersByTime(10_000);
});
afterEach(() => vi.useRealTimers());

function Bar() {
  return (
    <>
      <IconButton icon="search" label="Search messages" shortcut="Ctrl F" />
      <IconButton icon="people" label="Members" />
    </>
  );
}

describe('Tooltip', () => {
  it('appears after the pointer has rested on the control', () => {
    render(<Bar />);
    point(button('Search messages'));
    wait(449);
    expect(hint()).toBeNull();
    wait(1);
    expect(hint()).toHaveTextContent('Search messagesCtrlF');
  });

  it('does not appear when the pointer only passes', () => {
    render(<Bar />);
    point(button('Members'));
    wait(200);
    fireEvent.pointerLeave(button('Members'), mouse);
    wait(1_000);
    expect(hint()).toBeNull();
  });

  it('stays away from a control that comes to a pointer at rest, until that moves', () => {
    render(<Bar />);
    fireEvent.pointerEnter(button('Members'), mouse);
    wait(1_000);
    expect(hint()).toBeNull();
    fireEvent.pointerMove(button('Members'), mouse);
    wait(450);
    expect(hint()).toBeVisible();
  });

  it('gives way to a control that it covers', () => {
    render(<Bar />);
    let below: Element[] = [document.body];
    document.elementsFromPoint = () => [hint()!, ...below];
    onTestFinished(() => { Reflect.deleteProperty(document, 'elementsFromPoint'); });
    point(button('Members'));
    wait(450);
    fireEvent.pointerMove(hint()!, mouse);
    expect(hint()).toBeVisible();
    below = [button('Search messages'), document.body];
    fireEvent.pointerMove(hint()!, mouse);
    expect(hint()).toBeNull();
  });

  it('stays while the pointer is on it, and leaves soon after', () => {
    render(<Bar />);
    point(button('Members'));
    wait(450);
    fireEvent.pointerLeave(button('Members'), mouse);
    fireEvent.pointerEnter(hint()!, mouse);
    wait(1_000);
    expect(hint()).toBeVisible();
    fireEvent.pointerLeave(hint()!, mouse);
    wait(120);
    expect(hint()).toBeNull();
  });

  it('appears at once when the pointer moves on along a row of controls', () => {
    render(<Bar />);
    point(button('Search messages'));
    wait(450);
    fireEvent.pointerLeave(button('Search messages'), mouse);
    wait(120);
    point(button('Members'));
    expect(hint()).toHaveTextContent('Members');
  });

  it('appears at once with keyboard focus, and goes with it', () => {
    render(<Bar />);
    act(() => button('Members').focus());
    expect(hint()).toHaveTextContent('Members');
    act(() => button('Members').blur());
    expect(hint()).toBeNull();
  });

  it.each(['disabled', 'busy'])('says what a control is for while it is %s too', (state) => {
    applyKitStyles();
    const off = { [state]: true };
    render(<><Button {...off}>Create</Button><IconButton icon="search" label="Search" {...off} /></>);
    // Events reach everything in a test. In a browser this decides whether the pointer does.
    expect(button('Create')).toHaveStyle({ pointerEvents: 'none' });
    expect(button('Search')).toHaveStyle({ pointerEvents: 'auto' });
    point(button('Search'));
    wait(450);
    expect(hint()).toHaveTextContent('Search');
    fireEvent.pointerLeave(button('Search'), mouse);
    wait(120);
    expect(hint()).toBeNull();
    act(() => button('Search').focus());
    expect(button('Search')).toHaveFocus();
    expect(hint()).toHaveTextContent('Search');
  });

  it('stays away when focus was moved for the person', () => {
    render(<Bar />);
    act(() => moveFocusQuietly(() => button('Members').focus()));
    expect(button('Members')).toHaveFocus();
    expect(hint()).toBeNull();
  });

  it('hides with Esc without using up the key', () => {
    render(<Bar />);
    act(() => button('Members').focus());
    expect(fireEvent.keyDown(button('Members'), { key: 'Escape' })).toBe(true);
    expect(hint()).toBeNull();
    expect(button('Members')).toHaveFocus();
  });

  it('hides when the control is used', () => {
    render(<Bar />);
    point(button('Members'));
    wait(450);
    press(button('Members'));
    expect(hint()).toBeNull();
  });

  it('never appears on touch', () => {
    render(<Bar />);
    fireEvent.pointerEnter(button('Members'), { pointerType: 'touch' });
    fireEvent.pointerDown(button('Members'), finger);
    wait(1_000);
    expect(hint()).toBeNull();
  });

  it('appears under a finger that rests, where someone asked for that, until the next press', () => {
    render(<><Tooltip label="You and Mara" hold><button>Fire, 2</button></Tooltip><button>Elsewhere</button></>);
    fireEvent.pointerDown(button('Fire, 2'), finger);
    wait(499);
    expect(hint()).toBeNull();
    wait(1);
    expect(hint()).toHaveTextContent('You and Mara');
    fireEvent.pointerUp(button('Fire, 2'), finger);
    fireEvent.click(button('Fire, 2'), { detail: 1 });
    expect(hint()).toBeVisible();
    fireEvent.pointerDown(hint()!, finger);
    expect(hint()).toBeVisible();
    fireEvent.pointerDown(button('Elsewhere'), finger);
    expect(hint()).toBeNull();
  });

  it('tells a finger what a control is for that ignores it, but not a busy one', () => {
    render(<>
      <IconButton icon="smile" label="No more reactions fit here" disabled />
      <IconButton icon="search" label="Search" busy />
      <button>Elsewhere</button>
    </>);
    const tap = (name: string) => {
      fireEvent.pointerDown(button(name), finger);
      fireEvent.pointerUp(button(name), finger);
      fireEvent.click(button(name), { detail: 1 });
    };
    tap('Search');
    expect(hint()).toBeNull();
    tap('No more reactions fit here');
    expect(hint()).toHaveTextContent('No more reactions fit here');
    tap('Elsewhere');
    expect(hint()).toBeNull();
    // The hint of a mouse goes with a press, as before.
    press(button('No more reactions fit here'));
    expect(hint()).toBeNull();
  });

  it('stays away from a control whose own menu is open', () => {
    render(<IconButton icon="more" label="More" aria-expanded />);
    act(() => button('More').focus());
    expect(hint()).toBeNull();
  });

  it('can appear only for text that is cut off', () => {
    render(<Tooltip label="A very long channel name" whenCut><button>A very long channel name</button></Tooltip>);
    const row = button('A very long channel name');
    act(() => row.focus());
    expect(hint()).toBeNull();
    act(() => row.blur());
    vi.spyOn(row, 'scrollWidth', 'get').mockReturnValue(300);
    vi.spyOn(row, 'clientWidth', 'get').mockReturnValue(200);
    act(() => row.focus());
    expect(hint()).toHaveTextContent('A very long channel name');
  });

  it('leaves the ref of the control to its owner', () => {
    const object = createRef<HTMLButtonElement>();
    const cleanUp = vi.fn();
    const callback = vi.fn(() => cleanUp);
    const { unmount } = render(
      <>
        <IconButton ref={object} icon="mic" label="Mute" />
        <IconButton ref={callback} icon="headphones" label="Deafen" />
      </>,
    );
    expect(object.current).toBe(button('Mute'));
    expect(callback).toHaveBeenCalledExactlyOnceWith(button('Deafen'));
    unmount();
    expect(object.current).toBeNull();
    expect(cleanUp).toHaveBeenCalledOnce();
  });
});
