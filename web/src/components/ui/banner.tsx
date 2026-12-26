import type { ReactNode } from 'react';

import { Icon, type IconName } from './icon';

const ICONS = { info: 'info', warning: 'warning', error: 'warning' } as const satisfies Record<string, IconName>;

interface BannerProps {
  tone: keyof typeof ICONS;
  /** One compact button, or two of which one only puts the message away. */
  action?: ReactNode;
  /** One sentence: what happened and what to do next. */
  children: ReactNode;
}

/** A message in the region it is about. Errors interrupt a screen reader; the rest wait. */
export function Banner({ tone, action, children }: BannerProps) {
  const role = tone === 'error' ? 'alert' : 'status';
  return (
    <div className={`ui-banner ui-banner--${tone}`}>
      <div className="ui-banner__text">
        <Icon name={ICONS[tone]} size={18} />
        {/* A new element for an error. Screen readers may miss a role that changes in place. */}
        <p key={role} role={role}>{children}</p>
      </div>
      {action && <div className="ui-banner__actions">{action}</div>}
    </div>
  );
}
