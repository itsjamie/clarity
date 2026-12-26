import { useRef, type CSSProperties, type PointerEvent, type ReactNode, type RefObject } from 'react';

import { Badge } from '@/components/ui/badge';
import { IconButton } from '@/components/ui/button';
import { Tabs } from '@/components/ui/tabs';

import type { RoomTab } from './room-panel-machine';
import type { RoomView } from './use-room-view';

const TABS = [
  { value: 'chat', label: 'Chat' },
  { value: 'people', label: 'People' },
  { value: 'stats', label: 'Stats' },
] as const;

/** Kept free between the card and the edges of the window. */
const EDGE_PX = 8;

/** Where the floating card was put, from the lower right of the window. */
export interface CardSpot {
  right: number;
  bottom: number;
}

interface RoomPanelProps {
  view: RoomView;
  tab: RoomTab;
  spot: CardSpot | null;
  onMove: (spot: CardSpot) => void;
  children: ReactNode;
}

/** The side panel of a room. Where it covers the picture it can be closed, and as a card moved. */
export function RoomPanel({ view, tab, spot, onMove, children }: RoomPanelProps) {
  const { place, unread } = view;
  const covers = place === 'drawer' || place === 'card';
  const tabs = TABS.map((entry) => entry.value === 'chat' && tab !== 'chat' && unread > 0
    ? { ...entry, badge: <Badge count={unread} /> }
    : entry);
  return (
    <aside
      ref={view.panel}
      aria-label="Room panel"
      className="room-panel"
      style={place === 'card' && spot
        ? { '--card-right': `${spot.right}px`, '--card-bottom': `${spot.bottom}px` } as CSSProperties
        : undefined}
    >
      {place === 'card' && <Grip card={view.panel} onMove={onMove} />}
      <Tabs
        label="Room panel"
        value={tab}
        tabs={tabs}
        onChange={view.selectTab}
        trailing={covers && <IconButton icon="close" label="Close panel" onClick={view.closePanel} />}
      >
        {children}
      </Tabs>
    </aside>
  );
}

function Grip({ card, onMove }: { card: RefObject<HTMLElement | null>; onMove: (spot: CardSpot) => void }) {
  // Where the card was taken hold of, from its own lower right.
  const hold = useRef<{ x: number; y: number } | null>(null);
  const take = (event: PointerEvent) => {
    if (event.button !== 0 || !card.current) return;
    const { right, bottom } = card.current.getBoundingClientRect();
    hold.current = { x: right - event.clientX, y: bottom - event.clientY };
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const move = (event: PointerEvent) => {
    if (!hold.current || !card.current) return;
    const { width, height } = card.current.getBoundingClientRect();
    onMove({
      right: within(window.innerWidth - event.clientX - hold.current.x, window.innerWidth - width),
      bottom: within(window.innerHeight - event.clientY - hold.current.y, window.innerHeight - height),
    });
  };
  return (
    <div
      className="room-grip"
      aria-hidden="true"
      onPointerDown={take}
      onPointerMove={move}
      onLostPointerCapture={() => { hold.current = null; }}
    />
  );
}

function within(value: number, room: number): number {
  return Math.round(Math.max(EDGE_PX, Math.min(value, room - EDGE_PX)));
}
