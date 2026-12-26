import { useLayoutEffect, useRef, useState } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';

import { PHONE, setMedia, TOUCH } from '@/testing/media';
import { press } from '@/testing/press';

import { IconButton } from './button';
import { Picker, PickerPanel, type PickerHandle, type PickerPlace } from './picker';
import type { Cell } from './picker-cells';

const words = Array.from({ length: 100 }, (_, index) => 'word ' + index);
const picked = vi.fn<(word?: string) => void>();
const pointed = vi.fn<(index?: number) => void>();

let handle: PickerHandle | null;

function Words({ place }: { place: PickerPlace }) {
  const panel = useRef<PickerHandle>(null);
  useLayoutEffect(() => { handle = panel.current; });
  const [text, setText] = useState('');
  const found = words.filter((word) => word.includes(text));
  const cells: Cell[] = found.map((_, index) => ({ left: (index % 4) * 80, top: Math.floor(index / 4) * 40, width: 80, height: 40 }));
  return (
    <PickerPanel
      {...place}
      ref={panel}
      label="Words"
      search={{ label: 'Search words', text, onChange: setText, onEnter: () => picked(found[0]) }}
      foot="Pick a word"
      cells={cells}
      onPoint={pointed}
    >
      {(cell) => found.map((word, index) => {
        const props = cell(index);
        return props && (
          <button key={word} {...props} onClick={() => { panel.current!.close(); picked(word); }}>{word}</button>
        );
      })}
    </PickerPanel>
  );
}

const sent = vi.fn((event: React.FormEvent) => event.preventDefault());

function Letter() {
  const box = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  return (
    <form onSubmit={sent}>
      <div ref={box}>
        <textarea ref={field} aria-label="Letter" />
        <Picker beside={box} field={field} trigger={(props) => <IconButton {...props} icon="smile" label="Add a word" />}>
          {(place) => <Words place={place} />}
        </Picker>
      </div>
      <button type="submit">Send</button>
    </form>
  );
}

const trigger = () => screen.getByRole('button', { name: 'Add a word' });
const panel = () => screen.queryByRole('dialog', { name: 'Words' });
const search = () => screen.getByRole<HTMLInputElement>('searchbox', { name: 'Search words' });
const letter = () => screen.getByRole('textbox', { name: 'Letter' });
const word = (index: number) => screen.getByRole('button', { name: 'word ' + index });
const key = (name: string, more = {}) => fireEvent.keyDown(document.activeElement!, { key: name, ...more });

beforeEach(() => {
  vi.clearAllMocks();
  render(<Letter />);
});

it('stands beside the whole box that its button is a part of', () => {
  vi.spyOn(letter().parentElement!, 'getBoundingClientRect').mockReturnValue(new DOMRect(100, 600, 500, 40));
  vi.spyOn(trigger(), 'getBoundingClientRect').mockReturnValue(new DOMRect(500, 604, 32, 32));
  press(trigger());
  vi.spyOn(panel()!, 'offsetWidth', 'get').mockReturnValue(352);
  fireEvent(window, new Event('resize'));
  // Its right end is at the one of the box.
  expect(panel()!.style.left).toBe('248px');
});

it('goes beside its button in a low window, but never over the box that it writes into', () => {
  render(<Picker trigger={(props) => <button {...props}>Word</button>}>{(place) => <Words place={place} />}</Picker>);
  const low = [
    vi.spyOn(window, 'innerHeight', 'get').mockReturnValue(400),
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(500, 260, 32, 32)),
  ];
  onTestFinished(() => low.forEach((spy) => spy.mockRestore()));
  press(trigger());
  expect(panel()).toHaveAttribute('data-side', 'top');
  expect(panel()).toHaveStyle({ maxHeight: '248px' });
  key('Escape');
  press(screen.getByRole('button', { name: 'Word' }));
  expect(panel()).toHaveAttribute('data-side', 'left');
  expect(panel()).toHaveStyle({ maxHeight: '384px' });
});

it('starts in the search, for a mouse and for the keyboard', () => {
  press(trigger());
  expect(search()).toHaveFocus();
  key('Escape');
  fireEvent.click(trigger());
  expect(search()).toHaveFocus();
});

it('does not bring up a keyboard on a touch screen, neither when it opens nor when it closes', () => {
  setMedia(TOUCH);
  press(trigger());
  expect(panel()).toHaveFocus();
  key('Escape');
  expect(panel()).toBeNull();
  expect(trigger()).toHaveFocus();
});

it('lies along the lower edge of a phone, and beside its anchor anywhere else', () => {
  press(trigger());
  expect(panel()).not.toHaveAttribute('data-docked');
  expect(panel()).toHaveStyle({ width: '352px', height: '400px' });
  // A small window that is worked with a mouse is no phone.
  act(() => setMedia(PHONE));
  expect(panel()).not.toHaveAttribute('data-docked');
  act(() => setMedia(PHONE, TOUCH));
  expect(panel()).toHaveAttribute('data-docked');
  // Nothing is left of its place beside the anchor.
  expect(panel()!.style).toMatchObject({ width: '', height: '', left: '', top: '', maxHeight: '' });
  expect(panel()).not.toHaveAttribute('data-side');
  act(() => setMedia(PHONE));
  expect(panel()).toHaveAttribute('data-side');
  expect(panel()).toHaveStyle({ width: '352px', height: '400px' });
});

describe('along the lower edge of a phone', () => {
  const finger = { pointerType: 'touch', isPrimary: true };
  const send = () => screen.getByRole('button', { name: 'Send' });
  const wait = (ms: number) => act(() => { vi.advanceTimersByTime(ms); });

  beforeEach(() => {
    vi.useFakeTimers();
    setMedia(PHONE, TOUCH);
    press(trigger());
  });
  afterEach(() => vi.useRealTimers());

  it('lets a tap elsewhere do what it does there, and closes with it', () => {
    fireEvent.pointerDown(send(), finger);
    fireEvent.pointerUp(send(), finger);
    // Without the panel the button would now lie somewhere else.
    act(() => send().focus());
    expect(panel()).toBeVisible();
    fireEvent.click(send());
    expect(sent).toHaveBeenCalledOnce();
    expect(panel()).toBeNull();
  });

  it('closes a moment after a tap that brings no click, as one on words on an iPhone', () => {
    fireEvent.pointerDown(document.body, finger);
    fireEvent.pointerUp(document.body, finger);
    wait(399);
    expect(panel()).toBeVisible();
    wait(1);
    expect(panel()).toBeNull();
  });

  it('stays open while a finger scrolls what lies above it', () => {
    fireEvent.pointerDown(document.body, finger);
    fireEvent.pointerCancel(document.body, finger);
    wait(1_000);
    expect(panel()).toBeVisible();
    fireEvent.pointerDown(document.body, finger);
    fireEvent.pointerUp(document.body, finger);
    wait(400);
    expect(panel()).toBeNull();
  });

  it('keeps the keyboard of its search up while a finger picks a result, so nothing moves away from under it', () => {
    act(() => search().focus());
    expect(fireEvent.mouseDown(word(3), finger)).toBe(false);
    // The search itself puts the cursor where someone presses.
    expect(fireEvent.mouseDown(search(), finger)).toBe(true);
  });
});

it('is as high as its list without a search, and starts at the first cell, on a phone beside its button too', () => {
  const cells: Cell[] = [0, 1].map((index) => ({ left: index * 40, top: 0, width: 40, height: 40 }));
  render(
    <Picker trigger={(props) => <button {...props}>Coin</button>}>
      {(place) => (
        <PickerPanel {...place} label="Sides" cells={cells} height={40}>
          {(cell) => ['Heads', 'Tails'].map((side, index) => <button key={side} {...cell(index)}>{side}</button>)}
        </PickerPanel>
      )}
    </Picker>,
  );
  const sides = () => screen.queryByRole('dialog', { name: 'Sides' });
  press(screen.getByRole('button', { name: 'Coin' }));
  expect(sides()!.style).toMatchObject({ width: '352px', height: '' });
  expect(screen.getByRole('button', { name: 'Heads' })).toHaveFocus();
  // There is nothing above the first line.
  key('ArrowUp');
  key('ArrowRight');
  expect(screen.getByRole('button', { name: 'Tails' })).toHaveFocus();
  act(() => setMedia(PHONE, TOUCH));
  expect(sides()).not.toHaveAttribute('data-docked');
});

it('leads with the keys from the search into the list and back', () => {
  press(trigger());
  key('ArrowDown');
  expect(word(0)).toHaveFocus();
  key('ArrowRight');
  key('ArrowDown');
  expect(word(5)).toHaveFocus();
  key('ArrowUp');
  key('ArrowUp');
  expect(search()).toHaveFocus();
  // Up from there has nowhere to go.
  key('ArrowUp');
  expect(search()).toHaveFocus();
});

it('sends what someone types to the search, wherever the focus is', () => {
  const shortcut = vi.fn();
  window.addEventListener('keydown', shortcut);
  onTestFinished(() => window.removeEventListener('keydown', shortcut));
  press(trigger());
  key('ArrowDown');
  key('v');
  expect(search()).toHaveFocus();
  key('ArrowDown');
  key('Backspace');
  expect(search()).toHaveFocus();
  key('ArrowDown');
  // Space presses the button, and a shortcut of the browser is no text.
  key(' ');
  key('f', { ctrlKey: true });
  expect(word(0)).toHaveFocus();
  // Letters do nothing on the page below meanwhile.
  expect(shortcut.mock.calls.map(([event]: KeyboardEvent[]) => event!.key)).toEqual(['f']);
});

it('empties the search with Esc, and closes with the next one', () => {
  press(trigger());
  fireEvent.change(search(), { target: { value: '42' } });
  expect(word(42)).toBeVisible();
  key('ArrowDown');
  key('Escape');
  expect(search()).toHaveValue('');
  expect(search()).toHaveFocus();
  key('Escape');
  expect(panel()).toBeNull();
  expect(letter()).toHaveFocus();
});

it('leaves Esc and Enter to an input method', () => {
  press(trigger());
  fireEvent.change(search(), { target: { value: '42' } });
  key('Escape', { isComposing: true });
  key('Enter', { isComposing: true });
  expect(search()).toHaveValue('42');
  expect(picked).not.toHaveBeenCalled();
});

it('takes the first result with Enter, and does not send the form around it', () => {
  press(trigger());
  fireEvent.change(search(), { target: { value: '7' } });
  expect(key('Enter')).toBe(false);
  key('Enter', { repeat: true });
  expect(picked.mock.calls).toEqual([['word 7']]);
});

it('leads from the search to a cell or to the panel, and picks nothing with a key that is still held', () => {
  picked.mockImplementationOnce(() => handle!.focus(1)).mockImplementationOnce(() => handle!.focus());
  press(trigger());
  key('Enter');
  expect(word(1)).toHaveFocus();
  // False when it is prevented, and then the button hears of no press.
  expect(key('Enter', { repeat: true })).toBe(false);
  expect(key('Enter')).toBe(true);
  key('ArrowUp');
  key('Enter');
  expect(panel()).toHaveFocus();
});

it('gives the focus back to the field, also when the button closes it', () => {
  press(trigger());
  press(word(3));
  expect(picked).toHaveBeenCalledWith('word 3');
  expect(panel()).toBeNull();
  expect(letter()).toHaveFocus();
  press(trigger());
  press(trigger());
  expect(panel()).toBeNull();
  expect(letter()).toHaveFocus();
});

it('closes with a press anywhere else in its box, and not twice with one on its button', () => {
  press(trigger());
  fireEvent.pointerDown(letter(), { pointerType: 'mouse' });
  expect(panel()).toBeNull();
  press(trigger());
  fireEvent.pointerDown(trigger(), { pointerType: 'mouse' });
  expect(panel()).toBeVisible();
});

it('draws only what is near the view, and always what has the focus', () => {
  press(trigger());
  const drawn = () => screen.getAllByRole('button', { name: /^word/u }).map(({ textContent }) => textContent);
  // jsdom has no sizes, so this is a list of 400 pixels.
  expect(drawn()).toEqual(words.slice(0, 80));
  key('ArrowDown');
  key('End');
  expect(word(99)).toHaveFocus();
  expect(drawn()).toEqual([...words.slice(0, 80), 'word 99']);
});

it('has one stop for Tab in the list, where someone is', () => {
  press(trigger());
  // Firefox stops at whatever scrolls.
  expect(word(0).closest('.ui-picker__list')).toHaveAttribute('tabindex', '-1');
  const stops = () => screen.getAllByRole('button', { name: /^word/u }).filter(({ tabIndex }) => tabIndex === 0).map(({ textContent }) => textContent);
  expect(stops()).toEqual(['word 0']);
  key('ArrowDown');
  key('ArrowRight');
  expect(stops()).toEqual(['word 1']);
  // Another search begins at its first result.
  fireEvent.change(search(), { target: { value: '9' } });
  expect(stops()).toEqual(['word 9']);
});

it('tells what the pointer or else the focus is on', () => {
  press(trigger());
  const last = () => pointed.mock.lastCall;
  key('ArrowDown');
  expect(last()).toEqual([0]);
  fireEvent.pointerOver(word(9), { pointerType: 'mouse' });
  expect(last()).toEqual([9]);
  fireEvent.pointerLeave(word(9).closest('.ui-picker__list')!, { pointerType: 'mouse' });
  expect(last()).toEqual([0]);
  act(() => search().focus());
  expect(last()).toEqual([undefined]);
  // A finger points at nothing before it picks.
  fireEvent.pointerOver(word(9), { pointerType: 'touch' });
  expect(last()).toEqual([undefined]);
});
