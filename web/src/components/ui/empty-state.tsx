import type { ReactNode } from 'react';

import { Icon, type IconName } from './icon';
import { Spinner } from './spinner';

interface EmptyStateProps {
  icon: IconName;
  /** Something is on its way. A spinner takes the place of the icon. */
  busy?: boolean;
  title: string;
  /** The heading level that fits where it is shown. */
  level?: 1 | 2 | 3;
  /** What fixes it, the main one first. */
  actions?: ReactNode;
  /** One sentence. */
  children?: ReactNode;
}

/** Why a view has nothing in it, and what to do about that. */
export function EmptyState({ icon, busy = false, title, level = 2, actions, children }: EmptyStateProps) {
  const Heading = `h${level}` as const;
  return (
    <div className="ui-empty">
      {busy ? <Spinner size={32} /> : <Icon name={icon} size={36} />}
      <Heading>{title}</Heading>
      {children && <p>{children}</p>}
      {actions && <div className="ui-empty__actions">{actions}</div>}
    </div>
  );
}
