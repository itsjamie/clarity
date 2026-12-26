import { useContext, useId, useImperativeHandle, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type Ref } from 'react';
import { flushSync } from 'react-dom';
import { Button, IconButton } from '@/components/ui/button';
import type { IconName } from '@/components/ui/icon';
import { PickerPanel, type PickerHandle, type PickerPlace } from '@/components/ui/picker';
import { Said, type Say } from '@/components/ui/said';
import { ignoreSecondPress } from '@/components/ui/second-press';
import { Tooltip } from '@/components/ui/tooltip';
import type { Emoji } from '@/generated/emoji';
import { useTouch } from '@/hooks/use-media';
import { emojiName, findEmoji } from '@/lib/emoji/emoji-list';
import { canDraw, offeredEmoji, searchOffered } from '@/lib/emoji/offered-emoji';
import { loadAppSettings, QUICK_REACTIONS } from '@/lib/settings/app-settings';
import { QuickReactions } from '../../session/groups-context';
import { layOut, sectionAt, type Section } from './emoji-layout';
import { chosenIn, emojiPanelTransition, isFull, type EmojiPanelEvent, type EmojiPanelState, type Places } from './emoji-panel-machine';

const QUICK = 'Quick reactions';
const FULL = 'Five is the most. Take one out first.';

interface EmojiPanelProps {
  place: PickerPlace;
  /** Which emoji someone has under a message, and which it still takes. Missing
   * when they write. */
  reacting?: { mine: (emoji: string) => boolean; takes: (emoji: string) => boolean };
  /** With Shift held the panel stays, to pick several. */
  onPick: (emoji: string, stay: boolean) => void;
}

const known = (texts: readonly string[]) => texts.flatMap(text => findEmoji(text) ?? []).filter(canDraw);

/** Every emoji there is, to search and to pick from. For a message it also has
 * the quick reactions, and the place to change them. */
export function EmojiPanel({ place, reacting, onPick }: EmojiPanelProps) {
  const panel = useRef<PickerHandle>(null);
  const foot = useRef<(emoji?: Emoji) => void>(null);
  const edit = useRef<HTMLButtonElement>(null);
  const said = useRef<Say>(null);
  /** Whether Shift was held with the last key. Firefox leaves it out of the click that the key makes. */
  const shift = useRef(false);
  const touch = useTouch();
  const hint = 'Up to five. ' + (touch ? 'Hold a message to see them.' : 'They stand beside the message you point at.');
  const [quick, choose] = useContext(QuickReactions);
  const [state, setState] = useState<EmojiPanelState>({ kind: 'picking', text: '' });
  // As it was on opening, so nothing moves while someone picks several.
  const [recent] = useState(() => known(loadAppSettings().recentEmoji));
  const [width, setWidth] = useState(320);
  const [current, setCurrent] = useState(0);

  const editing = state.kind === 'editing';
  const offersQuick = !!reacting && !editing;
  const sections = useMemo(() => {
    const own: Section[] = [];
    if (offersQuick) own.push({ name: QUICK, emoji: known(quick), hint });
    if (recent.length > 0) own.push({ name: 'Recently used', emoji: recent });
    return { own: own.length, all: [...own, ...offeredEmoji()] };
  }, [hint, offersQuick, quick, recent]);
  const search = state.text.trim();
  const found = useMemo(() => search ? [{ name: '', emoji: searchOffered(search) }] : undefined, [search]);
  const first = found?.[0]?.emoji[0];
  const side = touch ? 44 : 40;
  const whole = useMemo(() => layOut(sections.all, width, side), [sections, width, side]);
  const { cells, heads, height } = useMemo(() => found ? layOut(found, width, side) : whole, [found, whole, width, side]);

  const apply = (event: EmojiPanelEvent) => {
    const next = emojiPanelTransition(state, event);
    setState(next);
    if (event.kind === 'fill' || event.kind === 'empty') {
      if (next.kind === 'editing' && next !== state) choose(chosenIn(next.places));
    }
  };
  const press = ({ text }: Emoji, event: KeyboardEvent | MouseEvent, stay = event.shiftKey) => {
    const name = emojiName(text);
    if (editing) {
      said.current!(state.places.includes(text) ? name + ' is there already.' : isFull(state.places) ? FULL : name + ' added.');
      return apply({ kind: 'fill', emoji: text });
    }
    if (reacting && !reacting.takes(text)) return;
    if (stay && !reacting) said.current!(name + ' added.');
    if (!stay) {
      // The next key of someone who writes is for the text.
      if (reacting || event.detail > 0) ignoreSecondPress(event);
      panel.current!.close();
    }
    onPick(text, stay);
  };
  const isOff = (text: string) => editing ? isFull(state.places) || state.places.includes(text) : !!reacting && !reacting.takes(text);
  const goTo = (category: number) => {
    flushSync(() => apply({ kind: 'search', text: '' }));
    const { top, first } = whole.heads[sections.own + category]!;
    panel.current!.scrollTo(top, first);
  };
  const finish = (event: MouseEvent) => {
    ignoreSecondPress(event);
    flushSync(() => apply({ kind: 'done' }));
    panel.current!.scrollTo(0);
    edit.current?.focus({ preventScroll: true });
  };

  return (
    <PickerPanel {...place} ref={panel} label={reacting ? 'Reactions' : 'Emoji'} cells={cells} height={height}
      search={{
        label: 'Search emoji', text: state.text, onChange: text => apply({ kind: 'search', text }),
        onEnter: event => { if (first) press(first, event); },
      }}
      bar={<>
        <CategoryBar current={found ? undefined : current - sections.own} onPick={goTo} />
        {editing && <QuickPlaces places={state.places} hint={hint} onDone={finish} onEmpty={place => {
          said.current!(emojiName(state.places[place]!) + ' taken out.');
          apply({ kind: 'empty', place });
        }} />}
        <Said ref={said} />
      </>}
      onView={view => {
        setWidth(view.width);
        setCurrent(sectionAt(whole.heads, whole.height, view));
      }}
      onPoint={index => foot.current?.(index === undefined ? undefined : heads.flatMap(({ emoji }) => emoji)[index])}
      foot={!touch && <Foot ref={foot} prompt={reacting ? 'Pick a reaction' : 'Pick an emoji'} />}>
      {cell => <>
        {heads.map(({ name, hint, emoji, top, first }) => <div key={name} role="group" aria-label={name || 'Results'}>
          {name && <div className="emoji-panel__head" style={{ top }}>
            <h3>{name}</h3>
            {name === QUICK && <Button ref={edit} variant="ghost" size="sm" tabIndex={current === 0 ? 0 : -1}
              onClick={event => {
                // "Done" comes to the same place.
                ignoreSecondPress(event);
                apply({ kind: 'edit', places: QUICK_REACTIONS, chosen: known(quick).map(({ text }) => text) });
              }}>Edit</Button>}
          </div>}
          {hint && emoji.length === 0 && <p className="emoji-panel__hint" style={{ top }}>{hint}</p>}
          {emoji.map((item, index) => {
            const props = cell(first + index);
            return props && <button key={item.text} type="button" {...props} className="emoji-panel__cell" aria-label={emojiName(item.text)}
              aria-pressed={reacting && !editing ? reacting.mine(item.text) : undefined} aria-disabled={isOff(item.text) || undefined}
              onKeyDown={event => { shift.current = event.shiftKey; }}
              onClick={event => press(item, event, event.shiftKey || (event.detail === 0 && shift.current))}>{item.text}</button>;
          })}
        </div>)}
        {/* It stays in the page, so a screen reader hears of the words that come into it. */}
        <p className={found && !first ? 'emoji-panel__none' : 'sr-only'} role="status">{found && (first
          ? cells.length + ' found.' + (isOff(first.text) ? '' : ' Enter takes ' + emojiName(first.text) + '.')
          : <>No emoji for “<bdi>{search}</bdi>”.</>)}</p>
      </>}
    </PickerPanel>
  );
}

/** The emoji under the pointer or the focus, large and with its name. It
 * follows every move, so it draws without the rest of the panel. */
function Foot({ ref, prompt }: { ref: Ref<(emoji?: Emoji) => void>; prompt: string }) {
  const [emoji, show] = useState<Emoji>();
  useImperativeHandle(ref, () => show, []);
  return emoji ? <><span className="emoji-panel__large">{emoji.text}</span> {emojiName(emoji.text)}</> : prompt;
}

/** In the order of the categories. */
const icons: IconName[] = ['emoji-smileys', 'emoji-people', 'emoji-nature', 'emoji-food', 'emoji-travel', 'emoji-activities', 'emoji-objects', 'emoji-symbols', 'emoji-flags'];

/** Leads to a category, and marks the one at the top of the list. Tab stops
 * here once. */
function CategoryBar({ current, onPick }: { current?: number; onPick: (category: number) => void }) {
  const [focused, setFocused] = useState<number>();
  const stop = focused ?? Math.max(0, current ?? 0);
  const move = (event: KeyboardEvent<HTMLElement>) => {
    const buttons = [...event.currentTarget.querySelectorAll('button')];
    const at = buttons.indexOf(event.target as HTMLButtonElement);
    const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: -1 }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    buttons.at(to % buttons.length)!.focus();
  };
  return <div className="emoji-panel__bar" role="toolbar" aria-label="Categories" onKeyDown={move} onBlur={() => setFocused(undefined)}>
    {offeredEmoji().map(({ name }, index) => <IconButton key={name} icon={icons[index]!} label={name} size="sm" tooltipSide="bottom" tabIndex={index === stop ? 0 : -1}
      aria-current={index === current || undefined} onFocus={() => setFocused(index)} onClick={() => onPick(index)} />)}
  </div>;
}

/** Where someone chooses their quick reactions. It stays above the list, so
 * they see what a press below does. */
function QuickPlaces({ places, hint, onEmpty, onDone }: { places: Places; hint: string; onEmpty: (place: number) => void; onDone: (event: MouseEvent) => void }) {
  const id = useId();
  const full = isFull(places);
  return <div className="quick-places" role="group" aria-labelledby={id}>
    <div className="quick-places__head">
      <h3 id={id}>{QUICK}</h3>
      <Button size="sm" autoFocus onClick={onDone}>Done</Button>
    </div>
    <p className="quick-places__hint" role="status" data-full={full || undefined}>{full ? FULL : hint}</p>
    <div className="quick-places__row">
      {places.map((emoji, place) => {
        const name = emoji ? 'Take out ' + emojiName(emoji) : 'Free place';
        return <Tooltip key={place} side="bottom" label={name} off={!emoji}>
          <button type="button" className="quick-places__place" aria-disabled={!emoji || undefined} aria-label={name}
            onClick={() => { if (emoji) onEmpty(place); }}>{emoji}</button>
        </Tooltip>;
      })}
    </div>
  </div>;
}
