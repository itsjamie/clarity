import { useId, useRef, type MouseEvent, type ReactNode } from 'react';
import { Link, type LinkProps } from 'react-router-dom';

import { IconButton } from './button';
import { cx } from './cx';
import { Icon, type IconName } from './icon';
import { Menu } from './menu';
import { Tooltip } from './tooltip';
import type { PopupTrigger } from './use-popup';

interface NavRowProps {
  label: string;
  /** Quiet words after the label, such as "(you)". */
  note?: string;
  icon?: IconName;
  /** An `Avatar` in place of the icon. The row is then a little taller. */
  avatar?: ReactNode;
  /** A second, quieter line, such as "Last seen yesterday". */
  caption?: ReactNode;
  /** Makes the row a link. */
  to?: LinkProps['to'];
  /** The link takes the place of this page in the browser history. */
  replace?: boolean;
  /** Makes the row a button, or runs before the link is followed. With neither, it only shows. */
  onClick?: (event: MouseEvent<HTMLElement>) => void;
  /** Makes the row the button that opens a `Menu` or `Popover`. Pass on what its `trigger` gets. */
  popup?: PopupTrigger;
  /** This is the place that is open. */
  selected?: boolean;
  /** Bright and heavier. Say how much is new with `badge`. */
  unread?: boolean;
  /** Muted, ended or offline, or only the offer to add something. */
  dimmed?: boolean;
  /** You are in it right now, such as the voice channel of the call. The icon is green. Say it in
   * words too. */
  live?: boolean;
  /** Always at the end: a `StatusIcon`, a `StatusPill`, or one small button such as "Join". */
  status?: ReactNode;
  /** A `Badge`, after everything else. */
  badge?: ReactNode;
  /** Small icon buttons for this row. They show while it is selected, hovered or has keyboard
   * focus, and always on a touch screen. */
  actions?: ReactNode;
  /** `MenuItem`s behind a "More" button, a right click and a long press. */
  menu?: ReactNode;
  /** Belongs to the row above, such as a person in a voice channel. */
  indent?: boolean;
}

/**
 * A line in a sidebar or list. All of it is one link or button named by the label. What stands
 * around the label describes it, and the actions are controls of their own.
 */
export function NavRow({
  label, note, icon, avatar, caption, to, replace, onClick, popup, selected = false, unread = false,
  dimmed = false, live = false, status, badge, actions, menu, indent = false,
}: NavRowProps) {
  const row = useRef<HTMLDivElement>(null);
  const id = useId();
  const main = {
    className: 'ui-nav-row__main',
    'aria-describedby': cx(
      Boolean(avatar) && `${id}-avatar`,
      Boolean(caption) && `${id}-caption`,
      Boolean(status) && `${id}-status`,
      Boolean(badge || unread) && `${id}-badge`,
    ) || undefined,
    onClick,
    children: (
      <>
        <span className="ui-nav-row__label">{label}</span>
        {note && <span className="ui-nav-row__note">{note}</span>}
      </>
    ),
  };
  return (
    <div
      ref={row}
      className={cx(
        'ui-nav-row',
        selected && 'ui-nav-row--selected',
        unread && 'ui-nav-row--unread',
        dimmed && 'ui-nav-row--dimmed',
        live && 'ui-nav-row--live',
        indent && 'ui-nav-row--indent',
        Boolean(avatar) && 'ui-nav-row--avatar',
        Boolean(caption) && 'ui-nav-row--tall',
        (to || onClick || popup) && 'ui-nav-row--control',
      )}
    >
      {(avatar || icon) && (
        <span id={`${id}-avatar`} className="ui-nav-row__lead">
          {avatar ?? <Icon name={icon!} size={18} />}
        </span>
      )}
      <span className="ui-nav-row__text">
        <Tooltip label={label} side="right" whenCut>
          {to
            ? <Link {...main} to={to} replace={replace} tabIndex={0} aria-current={selected ? 'page' : undefined} />
            : onClick || popup
              ? <button {...main} {...popup} type="button" tabIndex={0} aria-current={selected || undefined} />
              : <span className={main.className}>{main.children}</span>}
        </Tooltip>
        {caption && <span id={`${id}-caption`} className="ui-nav-row__caption">{caption}</span>}
      </span>
      {(actions || menu) && (
        <span className="ui-nav-row__actions">
          {actions}
          {menu && (
            <Menu
              align="end"
              contextFor={row}
              trigger={(props) => (
                <IconButton {...props} icon="more" size="sm" label={`Options for ${label}`} />
              )}
            >
              {menu}
            </Menu>
          )}
        </span>
      )}
      {status && <span id={`${id}-status`} className="ui-nav-row__status" onClick={passOn}>{status}</span>}
      {badge
        ? <span id={`${id}-badge`} className="ui-nav-row__badge">{badge}</span>
        : unread && <span id={`${id}-badge`} className="sr-only">Unread</span>}
    </div>
  );
}

/** A state lies above the control of its row, to show what it means. A press on it is for the row. */
function passOn({ target, currentTarget }: MouseEvent<HTMLElement>) {
  if ((target as Element).closest('a, button')) return;
  currentTarget.parentElement!.querySelector<HTMLElement>('.ui-nav-row__main')!.click();
}

interface NavSectionProps {
  title: string;
  /** A small icon button beside the title, such as "Add a channel". */
  action?: ReactNode;
  /** One quiet line under the title: why it is empty, or what does not work here. */
  note?: ReactNode;
  /** `NavRow`s. */
  children?: ReactNode;
}

/** Rows of one kind under a small heading. */
export function NavSection({ title, action, note, children }: NavSectionProps) {
  const id = useId();
  return (
    <div role="group" aria-labelledby={`${id}-title`} className="ui-nav-section">
      <div className="ui-nav-section__head">
        <h3 id={`${id}-title`}>{title}</h3>
        {action}
      </div>
      {note && <p className="ui-nav-section__note">{note}</p>}
      {children}
    </div>
  );
}
