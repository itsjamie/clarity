import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { useState } from 'react';
import { Picker } from '@/components/ui/picker';
import { saveAppSettings } from '@/lib/settings/app-settings';
import { PHONE, setMedia, TOUCH } from '@/testing/media';
import { press } from '@/testing/press';
import { QuickReactions } from '../../session/groups-context';
import { EmojiPanel } from './emoji-panel';

const picked = vi.fn();
let quick: readonly string[];

function Opened({ first, mine, full }: { first: string[]; mine: string[]; full: boolean }) {
  const choice = useState(first);
  quick = choice[0];
  return <QuickReactions.Provider value={choice}>
    <Picker trigger={props => <button {...props}>Open</button>}>
      {place => <EmojiPanel place={place} onPick={picked} reacting={{ mine: emoji => mine.includes(emoji), takes: emoji => !full || mine.includes(emoji) }} />}
    </Picker>
  </QuickReactions.Provider>;
}
/** Opens the panel to react with, or the one to write with. */
function open({ first = ['👍', '❤️', '😂'], mine = [] as string[], full = false } = {}) {
  render(<Opened first={first} mine={mine} full={full} />);
  press(screen.getByRole('button', { name: 'Open' }));
}
const panel = () => within(screen.getByRole('dialog'));
const section = (name: string) => within(panel().getByRole('group', { name }));
const search = () => panel().getByRole('searchbox', { name: 'Search emoji' });
const type = (value: string) => fireEvent.change(search(), { target: { value } });
const key = (name: string, more = {}) => fireEvent.keyDown(document.activeElement!, { key: name, ...more });
const places = () => section('Quick reactions').getAllByRole('button').filter(({ ariaLabel }) => ariaLabel).map(({ ariaLabel }) => ariaLabel);
const foot = () => document.querySelector('.ui-picker__foot')?.textContent;
/** Everything that a screen reader hears in the panel. */
const said = () => panel().getAllByRole('status').map(({ textContent }) => textContent).filter(Boolean);

beforeEach(() => {
  vi.useFakeTimers();
  localStorage.clear();
  picked.mockReset();
});
afterEach(() => {
  act(() => {
    vi.runAllTimers();
    setMedia();
  });
  vi.useRealTimers();
});

it('has the quick reactions, what someone used last and nine categories, one after the other', () => {
  saveAppSettings({ recentEmoji: ['🐻', '🚀'] });
  open();
  expect(panel().getAllByRole('group').map(({ ariaLabel }) => ariaLabel)).toEqual([
    'Quick reactions', 'Recently used', 'Smileys & Emotion', 'People & Body', 'Animals & Nature', 'Food & Drink', 'Travel & Places', 'Activities', 'Objects', 'Symbols', 'Flags',
  ]);
  expect(section('Recently used').getAllByRole('button').map(({ ariaLabel }) => ariaLabel)).toEqual(['Bear', 'Rocket']);
  // Far fewer than there are: only what is in view, and a little around it.
  expect(panel().getAllByRole('button').length).toBeLessThan(200);
});

it('looks for an emoji, takes the first result with Enter, and says when there is none', () => {
  open();
  expect(search()).toHaveFocus();
  // Nobody asked for one yet.
  key('Enter');
  expect(picked).not.toHaveBeenCalled();
  type('party');
  expect(section('Results').getAllByRole('button').map(({ ariaLabel }) => ariaLabel)).toEqual(['Balloon', 'Birthday cake', 'Mirror ball', 'Party popper', 'Partying face']);
  expect(panel().queryByText('Smileys & Emotion')).toBeNull();
  expect(said()).toEqual(['5 found. Enter takes Balloon.']);
  type('xyz');
  expect(panel().getByText('No emoji for', { exact: false })).toHaveTextContent('No emoji for “xyz”.');
  expect(said()).toEqual(['No emoji for “xyz”.']);
  key('Enter');
  expect(picked).not.toHaveBeenCalled();
  type('');
  expect(said()).toEqual([]);
  type(' fire ');
  key('Enter');
  expect(picked).toHaveBeenCalledWith('🔥', false);
  expect(screen.queryByRole('dialog')).toBeNull();
});

it('stays open for several with Shift, and empties the search before Esc closes it', () => {
  open();
  type('fire');
  key('Enter', { shiftKey: true });
  fireEvent.click(section('Results').getAllByRole('button')[0]!, { shiftKey: true });
  // The click that a key makes in Firefox knows nothing of Shift.
  key('ArrowDown');
  key('Enter', { shiftKey: true });
  fireEvent.click(document.activeElement!);
  expect(picked.mock.calls).toEqual([['🔥', true], ['🔥', true], ['🔥', true]]);
  act(() => search().focus());
  key('Escape');
  expect(search()).toHaveValue('');
  expect(panel().getByText('Smileys & Emotion')).toBeInTheDocument();
  key('Escape');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.getByRole('button', { name: 'Open' })).toHaveFocus();
});

it('gives the second press of someone who presses twice to nobody', () => {
  open();
  const button = (name: string) => screen.getByRole('button', { name });
  const pressTwice = (first: string, below: string) => {
    for (const name of [first, below]) fireEvent.click(button(name), { detail: 1, clientX: 300 });
    act(() => { vi.advanceTimersByTime(400); });
  };
  pressTwice('Edit', 'Done');
  pressTwice('Done', 'Edit');
  pressTwice('Thumbs up', 'Open');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(picked).toHaveBeenCalledTimes(1);
});

it('names the emoji under the focus or the pointer below the list, and only without a finger', () => {
  open();
  expect(foot()).toBe('Pick a reaction');
  key('ArrowDown');
  expect(document.activeElement).toHaveAccessibleName('Thumbs up');
  expect(foot()).toBe('👍 Thumbs up');
  fireEvent.pointerOver(section('Smileys & Emotion').getByRole('button', { name: 'Grinning face' }), { pointerType: 'mouse' });
  expect(foot()).toBe('😀 Grinning face');
  key('Escape');
  act(() => setMedia(PHONE, TOUCH));
  press(screen.getByRole('button', { name: 'Open' }));
  expect(foot()).toBeUndefined();
  expect(search()).not.toHaveFocus();
});

it('leads to every category from one stop of the Tab key, and marks the one at the top', () => {
  open();
  const bar = within(panel().getByRole('toolbar', { name: 'Categories' }));
  const icons = bar.getAllByRole('button');
  expect(icons.map(({ ariaLabel }) => ariaLabel)).toEqual([
    'Smileys & Emotion', 'People & Body', 'Animals & Nature', 'Food & Drink', 'Travel & Places', 'Activities', 'Objects', 'Symbols', 'Flags',
  ]);
  const stops = () => icons.flatMap((icon, index) => icon.tabIndex === 0 ? [index] : []);
  // The quick reactions are at the top, and they have no icon.
  expect(bar.queryByRole('button', { current: true })).toBeNull();
  expect(stops()).toEqual([0]);
  act(() => icons[0]!.focus());
  key('ArrowLeft');
  expect(icons[8]).toHaveFocus();
  key('ArrowRight');
  key('ArrowRight');
  expect(icons[1]).toHaveFocus();
  expect(stops()).toEqual([1]);

  type('fire');
  const list = document.querySelector('.ui-picker__list')!;
  press(icons[3]!);
  expect(search()).toHaveValue('');
  expect(list.scrollTop).toBeGreaterThan(1_000);
  fireEvent.scroll(list);
  expect(bar.getByRole('button', { current: true })).toHaveAccessibleName('Food & Drink');
  expect(stops()).toEqual([3]);
  expect(panel().getByRole('button', { name: 'Grapes' })).toBeInTheDocument();
  // The stop goes along with the focus. Two of them would hold up Shift and Tab.
  act(() => icons[3]!.focus());
  key('ArrowRight');
  expect(stops()).toEqual([4]);
  act(() => search().focus());
  expect(stops()).toEqual([3]);
});

it('goes on from a category with its first emoji, also when that is not at the top of the list', () => {
  open();
  const list = document.querySelector('.ui-picker__list')!;
  press(panel().getByRole('button', { name: 'Flags' }));
  // The last category is short, and the list ends here.
  list.scrollTop -= 330;
  fireEvent.scroll(list);
  const stops = panel().getAllByRole('button').filter(({ dataset, tabIndex }) => dataset.cell && tabIndex === 0);
  expect(stops).toEqual([section('Flags').getAllByRole('button')[0]]);
});

it('shows which ones someone has, and picks none that the message does not take', () => {
  open({ mine: ['👍'], full: true });
  type('heart');
  expect(said()).toEqual([expect.stringMatching(/^\d+ found\.$/)]);
  type('');
  const quick = section('Quick reactions');
  expect(quick.getByRole('button', { name: 'Thumbs up' })).toHaveAttribute('aria-pressed', 'true');
  expect(quick.getByRole('button', { name: 'Red heart' })).toHaveAttribute('aria-pressed', 'false');
  expect(quick.getByRole('button', { name: 'Red heart' })).toHaveAttribute('aria-disabled', 'true');
  fireEvent.click(quick.getByRole('button', { name: 'Red heart' }));
  expect(picked).not.toHaveBeenCalled();
  fireEvent.click(quick.getByRole('button', { name: 'Thumbs up' }));
  expect(picked).toHaveBeenCalledWith('👍', false);
});

describe('the choice of the quick reactions', () => {
  const edit = () => press(panel().getByRole('button', { name: 'Edit' }));

  it('empties a place with a press on it, and fills the first free one from below', () => {
    open();
    edit();
    expect(panel().getByRole('button', { name: 'Done' })).toHaveFocus();
    expect(section('Quick reactions').getByRole('status')).toHaveTextContent('Up to five. They stand beside the message you point at.');
    expect(places()).toEqual(['Take out Thumbs up', 'Take out Red heart', 'Take out Face with tears of joy', 'Free place', 'Free place']);
    fireEvent.click(panel().getByRole('button', { name: 'Take out Red heart' }));
    expect(places()).toEqual(['Take out Thumbs up', 'Free place', 'Take out Face with tears of joy', 'Free place', 'Free place']);
    expect(quick).toEqual(['👍', '😂']);
    type('rocket');
    fireEvent.click(section('Results').getByRole('button', { name: 'Rocket' }));
    expect(places()).toEqual(['Take out Thumbs up', 'Take out Rocket', 'Take out Face with tears of joy', 'Free place', 'Free place']);
    expect(quick).toEqual(['👍', '🚀', '😂']);
    // Nothing went to a message, and the panel is still there.
    expect(picked).not.toHaveBeenCalled();

    press(panel().getByRole('button', { name: 'Done' }));
    expect(panel().getByRole('button', { name: 'Edit' })).toHaveFocus();
    expect(search()).toHaveValue('');
    expect(section('Quick reactions').getAllByRole('button').map(({ ariaLabel, textContent }) => ariaLabel ?? textContent)).toEqual(['Edit', 'Thumbs up', 'Rocket', 'Face with tears of joy']);
    fireEvent.click(section('Quick reactions').getByRole('button', { name: 'Rocket' }));
    expect(picked).toHaveBeenCalledWith('🚀', false);
  });

  it('takes five at most, and says how to go on', () => {
    open({ first: ['👍', '❤️', '😂', '🎉'] });
    edit();
    type('fire');
    fireEvent.keyDown(search(), { key: 'Enter' });
    expect(quick).toEqual(['👍', '❤️', '😂', '🎉', '🔥']);
    const line = section('Quick reactions').getByRole('status');
    expect(line).toHaveTextContent('Five is the most. Take one out first.');
    expect(line).toHaveAttribute('data-full');
    type('rocket');
    const rocket = section('Results').getByRole('button', { name: 'Rocket' });
    expect(rocket).toHaveAttribute('aria-disabled', 'true');
    fireEvent.click(rocket);
    expect(quick).toHaveLength(5);
    fireEvent.click(panel().getByRole('button', { name: 'Take out Thumbs up' }));
    expect(line).not.toHaveAttribute('data-full');
    fireEvent.click(rocket);
    expect(quick).toEqual(['🚀', '❤️', '😂', '🎉', '🔥']);
  });

  it('tells what each press did, and names the places for the pointer too', () => {
    open({ first: ['👍', '❤️', '😂', '🎉'] });
    edit();
    const enter = (name: string) => {
      type(name);
      fireEvent.keyDown(search(), { key: 'Enter' });
      return said();
    };
    const hint = 'Up to five. They stand beside the message you point at.', full = 'Five is the most. Take one out first.';
    expect(enter('Red heart').slice(0, 2)).toEqual([hint, 'Red heart is there already.']);
    expect(enter('Fire').slice(0, 2)).toEqual([full, 'Fire added.']);
    // It is said again to someone who goes on anyway.
    expect(enter('Rocket').slice(0, 2)).toEqual([full, full]);
    const thumb = panel().getByRole('button', { name: 'Take out Thumbs up' });
    act(() => thumb.focus());
    expect(screen.getByRole('tooltip')).toHaveTextContent('Take out Thumbs up');
    fireEvent.click(thumb);
    expect(said()).toContain('Thumbs up taken out.');
  });

  it('says how to see them on a touch screen, where nothing points', () => {
    act(() => setMedia(PHONE, TOUCH));
    open();
    edit();
    expect(panel().getByText('Up to five. Hold a message to see them.')).toBeInTheDocument();
  });

  it('can leave none, and says what the empty row is for', () => {
    open({ first: ['👍'] });
    edit();
    fireEvent.click(panel().getByRole('button', { name: 'Take out Thumbs up' }));
    press(panel().getByRole('button', { name: 'Done' }));
    expect(quick).toEqual([]);
    expect(section('Quick reactions').getByText('Up to five. They stand beside the message you point at.')).toBeInTheDocument();
  });

  it('ends when the panel closes, and keeps what was chosen until then', () => {
    open();
    edit();
    fireEvent.click(panel().getByRole('button', { name: 'Take out Red heart' }));
    key('Escape');
    expect(screen.queryByRole('dialog')).toBeNull();
    press(screen.getByRole('button', { name: 'Open' }));
    expect(panel().getByRole('button', { name: 'Edit' })).toBeInTheDocument();
    expect(places()).toEqual(['Thumbs up', 'Face with tears of joy']);
  });
});
