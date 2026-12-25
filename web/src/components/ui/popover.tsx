import type { ComponentProps, CSSProperties, ReactNode, RefObject } from 'react';

import { cx } from './cx';
import type { Align, Side } from './place-popup';
import { ClosePopup } from './popup-context';
import { PopupPanel } from './popup-panel';
import { usePopup, type PopupTrigger } from './use-popup';

const FOCUSABLE = 'input:not(:disabled), select:not(:disabled), textarea:not(:disabled), ' +
  'button:not(:disabled, [aria-disabled="true"]), a[href]';

interface PopoverLook {
  /** Names the panel for screen readers. */
  label: string;
  side?: Side;
  align?: Align;
  width?: number;
  className?: string;
  /** The content, or a function of what closes the popover. */
  children: ReactNode | ((close: () => void) => ReactNode);
}

interface PopoverProps extends PopoverLook {
  /** Renders the control that opens the popover. Spread the props onto it. */
  trigger: (props: PopupTrigger) => ReactNode;
  /** Also opens on a right click, a long press or the Menu key over this element. Render it
   * together with the popover. */
  contextFor?: RefObject<HTMLElement | null>;
}

/**
 * A small panel of controls beside the button that opens it: a profile card, audio settings. The
 * page stays usable, and a press anywhere else closes it. Use `Menu` for a list of actions,
 * `Picker` for many things to search and pick from, and `Dialog` for a question. Render dialogs
 * beside the popover, not in it.
 */
export function Popover({ trigger, contextFor, ...look }: PopoverProps) {
  const { popup, trigger: triggerProps, panelId, close } = usePopup('dialog', contextFor);
  return (
    <>
      {trigger(triggerProps)}
      {popup.kind === 'open' && (
        <PopoverPanel
          {...look}
          id={panelId}
          anchor={popup.anchor}
          point={popup.point}
          origin={popup.origin}
          keyboard={popup.entry !== 'panel'}
          onClose={close}
        />
      )}
    </>
  );
}

interface PopoverPanelProps extends PopoverLook,
  Pick<ComponentProps<typeof PopupPanel>, 'id' | 'anchor' | 'point' | 'origin' | 'onClose'> {
  /** The keyboard opened it, so the first control takes the focus. */
  keyboard: boolean;
}

/**
 * The panel by itself, for a list where any of many controls opens the same popover. Mounted means
 * open. A click on `anchor` does not close it, so what opened it does.
 */
export function PopoverPanel({
  label, side = 'bottom', align = 'start', width = 280, className, children, keyboard, ...panel
}: PopoverPanelProps) {
  return (
    <PopupPanel
      {...panel}
      role="dialog"
      aria-label={label}
      className={cx('ui-popover', className)}
      style={{ '--ui-popover-width': `${width}px` } as CSSProperties}
      side={side}
      align={align}
      entry={(node) => (keyboard ? node.querySelector<HTMLElement>(FOCUSABLE) : node)}
    >
      {typeof children === 'function' ? <ClosePopup.Consumer>{children}</ClosePopup.Consumer> : children}
    </PopupPanel>
  );
}
