import {
  useContext, useId, useRef,
  type KeyboardEvent, type PointerEvent, type ReactNode, type Ref, type RefObject,
} from 'react';

import { cx } from './cx';
import { returnFocus } from './focus';
import { Icon, type IconName } from './icon';
import { Keys } from './keys';
import { nextMenuItem } from './menu-keys';
import type { Align, Side } from './place-popup';
import { ClosePopup, ExclusiveGroup } from './popup-context';
import { PopupPanel } from './popup-panel';
import { ignoreSecondPress } from './second-press';
import { ariaKeys } from './shortcut';
import { Tooltip } from './tooltip';
import { usePopup, type PopupTrigger } from './use-popup';

/** Letters typed closer together than this spell one word. */
const TYPING_MS = 600;

interface MenuProps {
  /** Renders the control that opens the menu. Spread the props onto it. */
  trigger: (props: PopupTrigger) => ReactNode;
  side?: Side;
  align?: Align;
  /**
   * An element that also opens this menu on a right click, a long press or the Menu key. Render it
   * together with the menu. The trigger stays, so nobody depends on a hidden gesture.
   */
  contextFor?: RefObject<HTMLElement | null>;
  /** `MenuItem`, `MenuGroup`, `MenuRow` and `MenuSeparator`. */
  children: ReactNode;
}

/**
 * A button with a list of actions. Arrow keys, Home, End and typing move through it, Enter picks,
 * Esc closes, and focus returns to the trigger. Picking closes the menu before it acts, so an
 * action may open a dialog. Render that dialog beside the menu, not in it.
 */
export function Menu({ trigger, side = 'bottom', align = 'start', contextFor, children }: MenuProps) {
  const { popup, trigger: triggerProps, panelId, close } = usePopup('menu', contextFor);
  const typing = useRef({ text: '', at: 0 });

  const move = (event: KeyboardEvent<HTMLElement>) => {
    const items = itemsIn(event.currentTarget);
    const at = items.indexOf(document.activeElement as HTMLElement);
    let typed = '';
    if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
      // Letters choose an item here. They are not shortcuts of the page below.
      event.stopPropagation();
      const fresh = event.timeStamp - typing.current.at > TYPING_MS;
      typed = fresh ? event.key : typing.current.text + event.key;
      // Space picks the focused item unless it belongs to a word being typed.
      if (typed === ' ') return;
      typing.current = { text: typed, at: event.timeStamp };
    }
    const next = nextMenuItem(items.map(labelOf), at, event.key, typed, linesOf(items));
    if (next === null) return;
    event.preventDefault();
    items[next]!.focus();
  };

  return (
    <>
      {trigger(triggerProps)}
      {popup.kind === 'open' && (
        <PopupPanel
          role="menu"
          id={panelId}
          aria-labelledby={triggerProps.id}
          className="ui-menu"
          anchor={popup.anchor}
          point={popup.point}
          origin={popup.origin}
          side={side}
          align={align}
          entry={(panel) => {
            // What someone typed before it closed is no beginning of a word anymore.
            typing.current = { text: '', at: 0 };
            if (popup.entry === 'panel') return panel;
            return itemsIn(panel).at(popup.entry === 'first' ? 0 : -1);
          }}
          onClose={close}
          onKeyDown={(event) => {
            if (event.key !== 'Tab') return move(event);
            // Tab goes on from the control that opened the menu.
            returnFocus(popup.origin);
            close();
          }}
        >
          {children}
        </PopupPanel>
      )}
    </>
  );
}

interface MenuItemProps {
  icon?: IconName;
  /** Makes it an option with a check: one of several inside an exclusive `MenuGroup`, else on or off. */
  checked?: boolean;
  /** Red. Put these last, after a separator. */
  danger?: boolean;
  disabled?: boolean;
  /** Keys that do the same from anywhere, such as "Ctrl Shift M". */
  shortcut?: string;
  /** Quiet words after the label, such as why it is disabled. */
  note?: string;
  /** The name of an item that only shows a symbol. */
  label?: string;
  onSelect: () => void;
  children?: ReactNode;
}

export function MenuItem({ icon, checked, danger, disabled, shortcut, note, label, onSelect, children }: MenuItemProps) {
  const close = useContext(ClosePopup);
  const exclusive = useContext(ExclusiveGroup);
  const option = exclusive ? 'menuitemradio' : 'menuitemcheckbox';
  const item = (
    <button
      type="button"
      role={checked === undefined ? 'menuitem' : option}
      aria-label={label}
      aria-checked={checked}
      aria-disabled={disabled || undefined}
      aria-keyshortcuts={ariaKeys(shortcut)}
      tabIndex={-1}
      className={cx('ui-menu__item', danger && 'ui-menu__item--danger')}
      onPointerMove={highlight}
      onPointerLeave={unhighlight}
      onClick={(event) => {
        if (disabled) return;
        ignoreSecondPress(event);
        close();
        onSelect();
      }}
    >
      {icon && <Icon name={icon} size={16} />}
      {children && <span className="ui-menu__label">{children}{note && <>{' '}<span className="ui-menu__note">{note}</span></>}</span>}
      {shortcut && <Keys shortcut={shortcut} />}
      {checked !== undefined && <Icon name="check" size={16} className="ui-menu__check" />}
    </button>
  );
  return label ? <Tooltip label={label}>{item}</Tooltip> : item;
}

interface MenuGroupProps {
  /** Shown above the items, and read out as they are entered. */
  label: string;
  /** The items are one choice: exactly one is checked. */
  exclusive?: boolean;
  children: ReactNode;
}

export function MenuGroup({ label, exclusive = false, children }: MenuGroupProps) {
  const id = useId();
  return (
    <div role="group" aria-labelledby={id} className="ui-menu__group">
      <span id={id} className="ui-menu__heading">{label}</span>
      <ExclusiveGroup.Provider value={exclusive}>{children}</ExclusiveGroup.Provider>
    </div>
  );
}

/** Items side by side whose symbols say it all, such as reactions. Give each one a `label`. */
export function MenuRow({ ref, label, children }: { ref?: Ref<HTMLDivElement>; label: string; children: ReactNode }) {
  return <div ref={ref} role="group" aria-label={label} className="ui-menu__row">{children}</div>;
}

export function MenuSeparator() {
  return <div role="separator" className="ui-menu__separator" />;
}

function itemsIn(menu: HTMLElement): HTMLElement[] {
  return [...menu.querySelectorAll<HTMLElement>('[role^="menuitem"]')];
}

/** The words of an item, without the keys drawn after them. */
function labelOf(item: HTMLElement): string {
  return item.ariaLabel ?? item.querySelector('.ui-menu__label')!.textContent;
}

/** The line each item is on, counted from the top. */
function linesOf(items: HTMLElement[]): number[] {
  let line = -1;
  return items.map((item, index) => {
    const row = item.closest('.ui-menu__row');
    if (!row || row !== items[index - 1]?.closest('.ui-menu__row')) line++;
    return line;
  });
}

/** The pointer moves focus, so there is one highlighted item, never two. */
function highlight(event: PointerEvent<HTMLElement>) {
  const item = event.currentTarget;
  if (event.pointerType !== 'touch' && item !== document.activeElement) item.focus({ preventScroll: true });
}

function unhighlight(event: PointerEvent<HTMLElement>) {
  const menu = event.currentTarget.closest<HTMLElement>('[role="menu"]');
  if (event.currentTarget === document.activeElement) menu?.focus({ preventScroll: true });
}
