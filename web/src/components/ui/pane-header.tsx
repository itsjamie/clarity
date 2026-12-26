import type { ReactNode, Ref } from 'react';

import { IconButton } from './button';
import { Icon, type IconName } from './icon';
import { Spinner } from './spinner';
import { Tooltip } from './tooltip';

interface PaneHeaderProps {
  title: string;
  icon?: IconName;
  /** An `Avatar` in place of the icon, for a direct message. */
  avatar?: ReactNode;
  /** A `StatusPill`, a `StatusIcon` or a `Badge` after the title. It always shows whole. */
  status?: ReactNode;
  /** Quiet words after that, such as "3 here". They give way before the title does. */
  meta?: ReactNode;
  /** Shows Back before the title. Phones show one level at a time. */
  onBack?: () => void;
  /** A refresh is running while the content below stays. */
  busy?: boolean;
  /** 1 for the main pane, 2 for a side panel. */
  level?: 1 | 2;
  /** The heading, to give it focus when the pane changes. */
  titleRef?: Ref<HTMLHeadingElement>;
  /** Trailing buttons. */
  children?: ReactNode;
}

/** The 48 pixel bar at the top of a pane: where you are, then what you can do here. */
export function PaneHeader({
  title, icon, avatar, status, meta, onBack, busy = false, level = 1, titleRef, children,
}: PaneHeaderProps) {
  const Heading = `h${level}` as const;
  return (
    <header className="ui-pane-header">
      {onBack && <IconButton icon="arrow-left" label="Back" onClick={onBack} />}
      {avatar ?? (icon && <Icon name={icon} size={20} className="ui-pane-header__icon" />)}
      <div className="ui-pane-header__title">
        <Tooltip label={title} side="bottom" whenCut>
          <Heading ref={titleRef} tabIndex={-1}>{title}</Heading>
        </Tooltip>
        {status && <span className="ui-pane-header__status">{status}</span>}
        {meta && <span className="ui-pane-header__meta">{meta}</span>}
        {busy && <Spinner label="Loading" />}
      </div>
      {children && <div className="ui-pane-header__actions">{children}</div>}
    </header>
  );
}
