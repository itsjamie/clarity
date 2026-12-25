import type { ReactNode } from 'react';

import { StatusPill } from '@/components/ui/status-pill';
import { useNow } from '@/hooks/use-now';
import { formatRemaining } from '@/utils/format';

interface RoomMetaProps {
  live: boolean;
  /** What is going on, in a few words. Read out when it changes. */
  phrase?: string | null;
  /** A small `BarButton` after it, which is always in view. */
  control?: ReactNode;
  /** Quiet facts at the end. One that doesn't fit is not shown. */
  children?: ReactNode;
}

/** What the header says after the room's title. */
export function RoomMeta({ live, phrase, control, children }: RoomMetaProps) {
  return (
    <span className="room-meta">
      <span role="status" className="room-meta__state">
        {live && <StatusPill tone="live">LIVE</StatusPill>}
        {phrase && <span className="room-meta__phrase">{phrase}</span>}
      </span>
      {control}
      <span className="room-meta__facts">{children}</span>
    </span>
  );
}

/** How long the room stays open. It has its own clock, so nothing else has to redraw. */
export function TimeLeft({ until }: { until: string }) {
  const now = useNow(10_000);
  const left = formatRemaining(until, now);
  return <span className="room-meta__fact">{left === '0m' ? 'Under a minute left' : `${left} left`}</span>;
}
