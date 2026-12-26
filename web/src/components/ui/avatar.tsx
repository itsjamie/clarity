import type { CSSProperties } from 'react';

import { cx } from './cx';
import { Icon, type IconName } from './icon';
import { initials } from './initials';

interface AvatarProps {
  name: string;
  /** 20 for people in a voice channel, 24 in rows, 36 beside messages, 72 to 96 in a call. */
  size?: number;
  /** A dot at the lower right: filled while online, a ring while offline. */
  presence?: 'none' | 'offline' | 'online';
  /** Words beside it say whether they are here, so the dot is only drawn. */
  quiet?: boolean;
  /** A green ring while this person talks. */
  speaking?: boolean;
  className?: string;
}

/** Initials on a rounded square. The name belongs beside it, so only presence is read out. */
export function Avatar({ name, size = 36, presence = 'none', quiet = false, speaking = false, className }: AvatarProps) {
  return (
    <span
      className={cx('ui-avatar', className)}
      style={{ '--ui-avatar-size': `${size}px` } as CSSProperties}
      data-presence={presence === 'none' ? undefined : presence}
      data-speaking={speaking || undefined}
    >
      <span className="ui-avatar__tile" aria-hidden="true">{initials(name)}</span>
      {presence !== 'none' && (
        <>
          <span className="ui-avatar__dot" />
          {!quiet && <span className="sr-only">{presence === 'online' ? 'Online' : 'Offline'}</span>}
        </>
      )}
    </span>
  );
}

interface IconTileProps {
  icon: IconName;
  size?: number;
  /** `live` is green, for what goes on right now. `accent` marks the first thing to do. */
  tone?: 'neutral' | 'live' | 'accent';
}

/** An icon on the square of an avatar, for a row among rows with people. */
export function IconTile({ icon, size = 36, tone = 'neutral' }: IconTileProps) {
  return (
    <span
      className={`ui-avatar ui-avatar--${tone}`}
      style={{ '--ui-avatar-size': `${size}px` } as CSSProperties}
      aria-hidden="true"
    >
      <span className="ui-avatar__tile"><Icon name={icon} size={size / 2} /></span>
    </span>
  );
}
