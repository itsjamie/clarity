import { useId, type ComponentPropsWithRef, type MouseEvent, type ReactNode } from 'react';
import { Link, type LinkProps } from 'react-router-dom';

import { cx } from './cx';
import { Icon, type IconName } from './icon';
import type { Side } from './place-popup';
import { ariaKeys } from './shortcut';
import { Spinner } from './spinner';
import { Tooltip } from './tooltip';

/** One `primary` per view. `live` is green, for what runs right now and stops when pressed. Say what
 * runs with `aria-description`. `danger-solid` is only for the last step of a confirmation. */
export type ButtonVariant = 'primary' | 'neutral' | 'ghost' | 'live' | 'danger' | 'danger-solid';
/** 28, 32 and 40 pixels tall. An icon button's `lg` is the 44 square of the call bar. */
export type ButtonSize = 'sm' | 'md' | 'lg';

interface Look {
  variant?: ButtonVariant;
  size?: ButtonSize;
  icon?: IconName;
  /** Drawn after the label, such as the chevron of a button that opens a menu. */
  iconEnd?: IconName;
  /** Fills the width it is given. */
  full?: boolean;
}

interface ButtonProps extends Look, ComponentPropsWithRef<'button'> {
  /** Shows a spinner, keeps the width and ignores presses. Focus stays, unlike with `disabled`. */
  busy?: boolean;
  /** On or off, for a button that toggles something. */
  pressed?: boolean;
  children: ReactNode;
}

export function Button({
  variant, size, icon, iconEnd, full, busy = false, pressed, className, children, ...props
}: ButtonProps) {
  return (
    <button
      type="button"
      // Safari gives a clicked button focus only with a tab index. Dialogs and menus return it there.
      tabIndex={0}
      aria-pressed={pressed}
      {...props}
      {...(busy && BUSY)}
      className={cx(look({ variant, size, full }), className)}
    >
      <Face icon={icon} iconEnd={iconEnd} busy={busy} size={size}>{children}</Face>
    </button>
  );
}

interface ButtonLinkProps extends Look, Omit<LinkProps, 'children'> {
  children: ReactNode;
}

/** Goes somewhere but looks like a button. */
export function ButtonLink({
  variant, size, icon, iconEnd, full, className, children, ...props
}: ButtonLinkProps) {
  return (
    <Link tabIndex={0} {...props} className={cx(look({ variant, size, full }), className)}>
      <Face icon={icon} iconEnd={iconEnd} size={size}>{children}</Face>
    </Link>
  );
}

interface IconButtonProps extends Omit<ComponentPropsWithRef<'button'>, 'children' | 'aria-label'> {
  icon: IconName;
  /** The accessible name, and the tooltip. Say what pressing does, and keep it when toggled. */
  label: string;
  /** Keys that do the same, such as "Ctrl F". */
  shortcut?: string;
  /** One sentence that the name has no room for. The tooltip shows it under the name. */
  note?: string;
  variant?: ButtonVariant;
  size?: ButtonSize;
  /** On or off, for a toggle. On is violet, or red with `variant="danger"`. */
  pressed?: boolean;
  /** Ignores presses. Focus and the tooltip stay, so it can still be found and understood. */
  disabled?: boolean;
  /** Shows a spinner, and otherwise does the same. */
  busy?: boolean;
  /** A `Badge` at the upper right. */
  badge?: ReactNode;
  tooltipSide?: Side;
}

export function IconButton({
  icon, label, shortcut, note, variant = 'ghost', size = 'md', pressed, disabled = false, busy = false,
  badge, tooltipSide, className, ref, ...props
}: IconButtonProps) {
  const badgeId = useId();
  const pixels = ICON_BUTTON_ICON[size];
  return (
    <Tooltip label={label} shortcut={shortcut} note={note} side={tooltipSide} off={props['aria-expanded'] === true}>
      <button
        ref={ref}
        type="button"
        tabIndex={0}
        aria-label={label}
        aria-keyshortcuts={ariaKeys(shortcut)}
        aria-description={note}
        aria-describedby={badge ? badgeId : undefined}
        aria-pressed={pressed}
        {...props}
        {...(disabled && OFF)}
        {...(busy && BUSY)}
        className={cx(
          'ui-button ui-icon-button', `ui-button--${variant}`, `ui-icon-button--${size}`, className,
        )}
      >
        {busy ? <Spinner size={pixels} /> : <Icon name={icon} size={pixels} />}
        {badge && <span id={badgeId} className="ui-icon-button__badge">{badge}</span>}
      </button>
    </Tooltip>
  );
}

const ICON_BUTTON_ICON: Record<ButtonSize, number> = { sm: 16, md: 18, lg: 22 };

/**
 * Looks disabled and is read out that way. Unlike with the `disabled` attribute, the keyboard and
 * the pointer still reach it. Nothing starts from it, but what began earlier, such as a held
 * press, can still end.
 */
const OFF = {
  'aria-disabled': true,
  onClick: (event: MouseEvent) => {
    // Also stops Enter in a form field from submitting.
    event.preventDefault();
    event.stopPropagation();
  },
  // Focus stays where it is, so a stray tap does not take the keyboard away from a text field.
  onMouseDown: (event: MouseEvent) => event.preventDefault(),
  onPointerDown: undefined,
  onKeyDown: undefined,
};

const BUSY = { ...OFF, 'aria-busy': true };

function look({ variant = 'neutral', size = 'md', full }: Look): string {
  return cx('ui-button', `ui-button--${variant}`, `ui-button--${size}`, full && 'ui-button--full');
}

/** While busy the spinner takes the icon's place, or the label's when there is no icon. */
function Face({ icon, iconEnd, busy, size, children }: Look & { busy?: boolean; children: ReactNode }) {
  const pixels = size === 'lg' ? 18 : 16;
  return (
    <>
      {busy && !icon && <span className="ui-button__busy"><Spinner size={pixels} /></span>}
      {icon && (busy ? <Spinner size={pixels} /> : <Icon name={icon} size={pixels} />)}
      <span className="ui-button__label">{children}</span>
      {iconEnd && <Icon name={iconEnd} size={pixels} className="ui-button__end" />}
    </>
  );
}
