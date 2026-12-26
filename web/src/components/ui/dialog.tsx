import {
  useId, useLayoutEffect, useRef,
  type CSSProperties, type KeyboardEvent, type ReactNode, type RefObject,
} from 'react';

import { isComposing } from '@/utils/composition';

import { Banner } from './banner';
import { Button, IconButton } from './button';
import { cx } from './cx';
import { moveFocusQuietly, returnFocus } from './focus';
import { closingPresses, popupOrigins } from './open-popups';
import { stayOnTop } from './stay-on-top';

const FIELD = '.ui-dialog__body :is(input:not([type="hidden"]), select, textarea):not(:disabled)';
const PRIMARY = '.ui-dialog__footer .ui-button--primary';
/** Inputs where Enter would otherwise do nothing. */
const ENTER_INPUT = 'input:not([type="button"], [type="submit"], [type="reset"], [type="file"], [type="color"])';

interface DialogProps {
  title: string;
  /** One line under the title. */
  subtitle?: ReactNode;
  width?: number;
  /** Fills the window with something to look at. */
  full?: boolean;
  /** Buttons beside the close icon. */
  actions?: ReactNode;
  /** Esc, the close icon or a press outside asked to leave. Stop rendering the dialog here. */
  onClose: () => void;
  /** Takes focus on opening. Otherwise the first field does, then the primary button. */
  initialFocus?: RefObject<HTMLElement | null>;
  /** Cancel, then the primary button. Without a footer the dialog gets a close icon. */
  footer?: ReactNode;
  children?: ReactNode;
}

/**
 * A question or a short task on top of everything else. Mounted means open, and unmounting gives
 * focus back to what had it before. The page behind cannot be reached until then. Enter in a field
 * presses the enabled primary button of the footer.
 *
 * No shortcut of the page may fire meanwhile, so key presses and releases stop here on their way
 * up. What has to hear keys anyway, such as push to talk, listens on `window` in the capture
 * phase, which comes first.
 */
export function Dialog({ title, subtitle, width = 440, full, actions, onClose, initialFocus, footer, children }: DialogProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const pressedOutside = useRef(false);
  const id = useId();

  useLayoutEffect(() => {
    const node = dialog.current!;
    const before = document.activeElement as HTMLElement | null;
    const popup = before?.closest('.ui-popup');
    moveFocusQuietly(() => {
      node.showModal();
      (initialFocus?.current ?? firstStop(node)).focus();
    });
    let shownAgain = false;
    const release = stayOnTop(node, () => {
      shownAgain = true;
      // It still counts as open, and an open dialog cannot be shown.
      node.open = false;
      node.showModal();
    });
    // Keys go to the page itself once the focused control is removed or disabled.
    const stopLost = (event: Event) => { if (event.target === document.body) event.stopPropagation(); };
    document.addEventListener('keydown', stopLost);
    document.addEventListener('keyup', stopLost);
    return () => {
      release();
      document.removeEventListener('keydown', stopLost);
      document.removeEventListener('keyup', stopLost);
      moveFocusQuietly(() => node.close());
      // The browser gives focus back to what had it when the dialog was last shown.
      if (shownAgain) returnFocus(before);
      // The menu or popover it was opened from closed when this took focus.
      if (popup && !popup.isConnected) returnFocus(popupOrigins.get(popup) ?? null);
    };
  }, [initialFocus]);

  return (
    <dialog
      ref={dialog}
      className={cx('ui-layer ui-dialog', full && 'ui-dialog--full')}
      aria-labelledby={`${id}-title`}
      aria-describedby={subtitle ? `${id}-subtitle` : undefined}
      // React sends both up from dialogs and file inputs inside this one.
      onCancel={(event) => {
        if (event.target !== event.currentTarget) return;
        // The owner decides, and unmounts.
        event.preventDefault();
        onClose();
      }}
      onClose={(event) => {
        // The browser may close a dialog on a second Esc without asking.
        if (event.target === event.currentTarget && !event.currentTarget.open) onClose();
      }}
      onKeyDown={(event) => {
        event.stopPropagation();
        pressPrimary(event);
      }}
      onKeyUp={(event) => event.stopPropagation()}
      // Selecting text in a field may end outside. Only a press that starts there leaves.
      onPointerDown={(event) => {
        const outside = event.target === event.currentTarget;
        pressedOutside.current = outside && !closingPresses.has(event.nativeEvent);
      }}
      onClick={(event) => {
        if (pressedOutside.current && event.target === event.currentTarget) onClose();
      }}
    >
      <div className="ui-dialog__card" style={{ '--ui-dialog-width': `${width}px` } as CSSProperties}>
        <header className="ui-dialog__header">
          <h2 id={`${id}-title`} tabIndex={-1}>{title}</h2>
          {!footer && <div className="ui-dialog__actions">
            {actions}
            <IconButton icon="close" label="Close" size={full ? 'md' : 'sm'} onClick={onClose} />
          </div>}
          {subtitle && <p id={`${id}-subtitle`}>{subtitle}</p>}
        </header>
        {children && <div className="ui-dialog__body">{children}</div>}
        {footer && <footer className="ui-dialog__footer">{footer}</footer>}
      </div>
    </dialog>
  );
}

interface ConfirmDialogProps {
  /** The question, such as "Remove Mara from Weekend crew?". */
  title: string;
  /** What will happen or be lost. */
  body: ReactNode;
  /** Repeats the verb: "Remove Mara", not "OK". */
  confirm: string;
  cancel?: string;
  /** Deletes or ends something. Focus starts on Cancel, and Enter alone does not confirm. */
  danger?: boolean;
  /** The action is running, so it is too late to cancel. End it on success, failure or timeout. */
  busy?: boolean;
  /** Why it failed, and what to do next. */
  error?: ReactNode;
  onConfirm: () => void;
  onCancel: () => void;
}

/** Asks before something that cannot be undone, or that ends something else. */
export function ConfirmDialog({
  title, body, confirm, cancel = 'Cancel', danger = false, busy = false, error, onConfirm, onCancel,
}: ConfirmDialogProps) {
  return (
    <Dialog
      title={title}
      subtitle={body}
      onClose={() => { if (!busy) onCancel(); }}
      footer={
        <>
          <Button size="lg" disabled={busy} onClick={onCancel}>{cancel}</Button>
          <Button size="lg" variant={danger ? 'danger-solid' : 'primary'} busy={busy} onClick={onConfirm}>
            {confirm}
          </Button>
        </>
      }
    >
      {error && <Banner tone="error">{error}</Banner>}
    </Dialog>
  );
}

/** The first field, or the chosen one of a set of radio buttons. Then a button. Never the close icon. */
function firstStop(dialog: HTMLElement): HTMLElement {
  const field = dialog.querySelector<HTMLInputElement>(FIELD);
  if (field?.type === 'radio') {
    const chosen = dialog.querySelector<HTMLElement>('.ui-dialog__body input[type="radio"]:checked');
    return chosen ?? field;
  }
  return field ??
    dialog.querySelector<HTMLElement>(PRIMARY) ??
    dialog.querySelector<HTMLElement>('.ui-dialog__footer button') ??
    dialog.querySelector<HTMLElement>('h2')!;
}

function pressPrimary(event: KeyboardEvent<HTMLElement>) {
  if (event.key !== 'Enter' || event.defaultPrevented || isComposing(event.nativeEvent)) return;
  const from = event.target as HTMLElement;
  // A form submits by itself.
  if (!from.matches(ENTER_INPUT) || from.closest('form')) return;
  const primary = event.currentTarget.querySelector<HTMLButtonElement>(PRIMARY);
  if (!primary) return;
  event.preventDefault();
  primary.click();
}
