import {
  useImperativeHandle, useLayoutEffect, useRef, useState,
  type ComponentProps, type CSSProperties, type FocusEvent, type KeyboardEvent, type PointerEvent, type ReactNode,
  type Ref, type RefObject,
} from 'react';
import { flushSync } from 'react-dom';

import { touchFirst, usePhone, useTouch } from '@/hooks/use-media';
import { useSize } from '@/hooks/use-size';
import { isComposing } from '@/utils/composition';

import { SearchInput } from './field';
import { returnFocus } from './focus';
import { isNear, moveInCells, type Cell, type View } from './picker-cells';
import { PopupPanel } from './popup-panel';
import { usePopup, type PopupTrigger } from './use-popup';

const WIDTH = 352;
const HEIGHT = 400;
/** Below this the rows around the list leave too little of it. */
const LEAST = 300;
/** What the list has until its size is known. */
const GUESS = { width: WIDTH - 32, height: HEIGHT };
/** The list draws again after this many pixels of scrolling, and not after each one. */
const STEP = 80;
/** What stays in view above a cell that the keyboard goes to, such as the heading of its section. */
const ABOVE = 36;

/** Where a picker opens and what gets the focus back. Hand all of it on to the `PickerPanel`. */
export type PickerPlace = Pick<ComponentProps<typeof PopupPanel>, 'id' | 'anchor' | 'point' | 'origin' | 'field' | 'onClose'> &
  Partial<Pick<ComponentProps<typeof PopupPanel>, 'side' | 'align'>>;

interface PickerProps {
  /** Renders the control that opens the picker. Spread the props onto it. */
  trigger: (props: PopupTrigger) => ReactNode;
  /** Stands beside this element, such as the message box that the trigger is a part of. */
  beside?: RefObject<HTMLElement | null>;
  /** The text field that the picker is for. The cursor is there again when it closes. */
  field?: RefObject<HTMLElement | null>;
  /** The `PickerPanel`, with its content. It is there only while it is open. */
  children: (place: PickerPlace) => ReactNode;
}

/** A button that opens a `PickerPanel`. */
export function Picker({ trigger, beside, field, children }: PickerProps) {
  const { popup, trigger: props, panelId, close } = usePopup('dialog', undefined, beside);
  const press: PopupTrigger['onClick'] = (event) => {
    props.onClick(event);
    if (popup.kind === 'open' && !touchFirst()) field?.current?.focus();
  };
  return (
    <>
      {trigger({ ...props, onClick: press })}
      {popup.kind === 'open' && children({
        id: panelId, anchor: popup.anchor, point: popup.point, origin: popup.origin, field: field?.current, onClose: close,
      })}
    </>
  );
}

/** What the content of a picker can ask of it. */
export interface PickerHandle {
  /** Closes the panel and gives the focus back. Do this first, and then what the pick was for. */
  close: () => void;
  /** Scrolls the list. With a cell, Tab leads there next. */
  scrollTo: (top: number, cell?: number) => void;
  /** Moves the focus to a cell, or without one to the panel, which puts an on-screen keyboard away. */
  focus: (cell?: number) => void;
}

interface PickerSearch {
  /** The name of the field, such as "Search emoji". It stands in the field too. */
  label: string;
  text: string;
  onChange: (text: string) => void;
  /** Enter in the field, which usually takes the first result. */
  onEnter?: (event: KeyboardEvent) => void;
}

/** Spread onto the button of a cell, or render nothing when there is none: then it is out of view. */
export interface CellProps {
  'data-cell': number;
  tabIndex: 0 | -1;
  style: CSSProperties;
}

interface PickerPanelProps extends PickerPlace {
  ref?: Ref<PickerHandle>;
  /** Names the panel for screen readers. */
  label: string;
  /** Without it the panel is only as high as its list, and stays beside its anchor on a phone too. */
  search?: PickerSearch;
  /** Between the search and the list, such as a row of categories. */
  bar?: ReactNode;
  /** Below the list, on one line. A very low panel has no room for it. */
  foot?: ReactNode;
  /** Where each thing to pick lies in the list, in the order to read them, drawn or not. */
  cells: readonly Cell[];
  /** How tall the whole list is. Without it the list is as tall as what is in it. */
  height?: number;
  /** Hears which part of the list is on screen: at first, while it scrolls and when its size changes. */
  onView?: (view: View) => void;
  /** Hears which cell has the pointer on it, or else the focus. */
  onPoint?: (index: number | undefined) => void;
  /** Draws the cells that are in view, and anything between them. */
  children: (cell: (index: number) => CellProps | undefined) => ReactNode;
}

/**
 * A panel to search and pick from: emoji, GIFs. Mounted means open. It stands beside its anchor,
 * and on a phone it takes the lower half of the screen, where the keyboard was.
 *
 * Whatever someone types goes to the search. Down leads from there into the list, the arrow keys,
 * Home, End, Page Up and Page Down move in it, and Up from its first line leads back. Esc empties
 * the search and then closes. The search has the focus from the start, except on a touch screen.
 *
 * Only what is in view is drawn, and the cell with the focus.
 */
export function PickerPanel({
  ref, label, search, bar, foot, cells, height, onView, onPoint, children, side = 'top', align = 'end', ...place
}: PickerPanelProps) {
  const phone = usePhone();
  const docked = useTouch() && phone && !!search;
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const size = useSize(list);
  const { width, height: tall } = size.height ? size : GUESS;
  /** How far the list is scrolled, in whole steps. */
  const [top, setTop] = useState(0);
  /** The cell that had the focus last. It stays in the page, however far away it is. */
  const [stop, setStop] = useState(0);
  const view = { top, width, height: tall };
  const inView = (index: number) => {
    const cell = cells[index];
    // The view may begin up to a step further down than `top`.
    return !!cell && cell.top >= top && cell.top < top + STEP + tall;
  };
  // Tab goes to what someone sees.
  const tabStop = inView(stop) ? stop : Math.max(0, cells.findIndex((_, index) => inView(index)));

  const latest = useRef({ onView });
  latest.current = { onView };
  useLayoutEffect(() => {
    latest.current.onView?.({ top: list.current!.scrollTop, width, height: tall });
  }, [width, tall]);

  const text = search?.text;
  // Other results start at the first one.
  useLayoutEffect(() => {
    list.current!.scrollTop = 0;
    setTop(0);
    setStop(0);
  }, [text]);

  useImperativeHandle(ref, () => ({
    close: () => {
      returnFocus((!touchFirst() && place.field) || place.origin);
      place.onClose();
    },
    scrollTo: (to, cell = stop) => {
      list.current!.scrollTop = to;
      setStop(cell);
    },
    focus: (cell) => {
      if (cell === undefined) list.current!.closest<HTMLElement>('[role="dialog"]')!.focus();
      else goTo(cell);
    },
  }));

  const goTo = (index: number) => {
    const cell = cells[index];
    const scroller = list.current!;
    if (!cell) return;
    flushSync(() => setStop(index));
    scroller.querySelector<HTMLElement>(`[data-cell="${index}"]`)?.focus({ preventScroll: true });
    scroller.scrollTop = Math.min(cell.top - ABOVE, Math.max(scroller.scrollTop, cell.top + cell.height - tall + 8));
  };
  const goToSearch = () => {
    const field = input.current;
    field?.focus();
    field?.setSelectionRange(field.value.length, field.value.length);
  };
  const press = (event: KeyboardEvent<HTMLElement>) => {
    const { key, target } = event;
    if (event.defaultPrevented || isComposing(event.nativeEvent)) return;
    const searching = target === input.current;
    if (searching && key === 'Enter') {
      // It would send the form around the picker.
      event.preventDefault();
      if (!event.repeat) search?.onEnter?.(event);
      return;
    }
    // Someone holds it since the search, and picks nothing with that.
    if (key === 'Enter' && event.repeat) event.preventDefault();
    // AltGr writes characters, and reports as Ctrl and Alt.
    if ((event.ctrlKey || event.altKey || event.metaKey) && !event.getModifierState('AltGraph')) return;
    if (key.length === 1 || key === 'Backspace') {
      // Letters are not shortcuts of the page below.
      event.stopPropagation();
      // The character lands where the focus is once this is over. Space presses a button.
      if (!searching && key !== ' ') goToSearch();
      return;
    }
    const from = cellOf(target);
    let to: ReturnType<typeof moveInCells> = null;
    if (from !== undefined) to = moveInCells(cells, from, key, tall - ABOVE);
    else if (key === 'ArrowDown' && !event.shiftKey) to = cells.findIndex((cell) => cell.top >= list.current!.scrollTop);
    if (to === null) return;
    event.preventDefault();
    if (to === 'search') goToSearch();
    else goTo(to);
  };
  const point = (event: PointerEvent | FocusEvent, target: EventTarget | null) => {
    if ('pointerType' in event && event.pointerType === 'touch') return;
    onPoint?.(cellOf(target) ?? cellOf(document.activeElement));
  };

  return (
    <PopupPanel
      {...place}
      role="dialog"
      aria-label={label}
      className="ui-picker"
      style={docked ? undefined : { width: WIDTH, height: search && HEIGHT }}
      docked={docked}
      side={side}
      align={align}
      // Over a field it would cover what someone writes.
      least={search && !place.field ? LEAST : undefined}
      entry={() => (touchFirst() ? null : input.current ?? list.current!.querySelector<HTMLElement>('[data-cell]'))}
      onKeyDownCapture={(event) => {
        if (event.key !== 'Escape' || !search?.text || isComposing(event.nativeEvent)) return;
        event.preventDefault();
        event.stopPropagation();
        search.onChange('');
        goToSearch();
      }}
      onKeyDown={press}
      // The keyboard of the search goes with its focus, and the panel then drops from under a finger.
      onMouseDown={(event) => { if (docked && event.target !== input.current) event.preventDefault(); }}
    >
      {search && (
        <div className="ui-picker__search">
          <SearchInput ref={input} label={search.label} placeholder={search.label} value={search.text} onChange={search.onChange} />
        </div>
      )}
      {bar}
      <div
        ref={list}
        className="ui-picker__list"
        // Firefox stops with Tab at whatever scrolls.
        tabIndex={-1}
        onScroll={({ currentTarget: { scrollTop } }) => {
          setTop(Math.floor(scrollTop / STEP) * STEP);
          onView?.({ top: scrollTop, width, height: tall });
        }}
        onPointerOver={(event) => point(event, event.target)}
        onPointerLeave={(event) => point(event, null)}
        onFocus={(event) => {
          setStop(cellOf(event.target) ?? stop);
          point(event, event.target);
        }}
        onBlur={(event) => point(event, event.relatedTarget)}
      >
        <div className="ui-picker__cells" style={{ height }}>
          {children((index) => {
            const cell = cells[index];
            if (!cell || (index !== stop && !isNear(cell, view))) return undefined;
            const { left, top, width, height } = cell;
            return { 'data-cell': index, tabIndex: index === tabStop ? 0 : -1, style: { left, top, width, height } };
          })}
        </div>
      </div>
      {foot && <div className="ui-picker__foot">{foot}</div>}
    </PopupPanel>
  );
}

function cellOf(target: EventTarget | null): number | undefined {
  const cell = target instanceof Element && target.closest<HTMLElement>('[data-cell]');
  return cell ? Number(cell.dataset.cell) : undefined;
}
