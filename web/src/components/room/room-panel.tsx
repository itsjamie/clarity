import { useRef, type CSSProperties, type PointerEvent, type ReactNode, type RefObject } from 'react';

import { Badge } from '@/components/ui/badge';
import { IconButton } from '@/components/ui/button';
import { Menu, MenuItem } from '@/components/ui/menu';
import { Tabs } from '@/components/ui/tabs';

import type { RoomTab } from './room-panel-machine';
import { useWindowFrom } from './use-room-layout';
import type { RoomView } from './use-room-view';

const TABS = [
  { value: 'chat', label: 'Chat' },
  { value: 'people', label: 'People' },
  { value: 'stats', label: 'Stats' },
] as const;

/** Kept free between the card and the edges of the window. */
const EDGE_PX = 8;

/** Where the floating card was put, from the lower right of its space above the controls. */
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
  const wide = useWindowFrom(481);
  const movable = place === 'card' && wide;
  const tabs = TABS.map((entry) => entry.value === 'chat' && tab !== 'chat' && unread > 0
    ? { ...entry, badge: <Badge count={unread} /> }
    : entry);
  const content = (
    <aside
      ref={view.panel}
      aria-label="Room panel"
      className="room-panel"
      style={movable && spot
        ? { '--card-right': `${spot.right}px`, '--card-bottom': `${spot.bottom}px` } as CSSProperties
        : undefined}
    >
      {movable && <Grip card={view.panel} onMove={onMove} />}
      <Tabs
        label="Room panel"
        value={tab}
        tabs={tabs}
        onChange={view.selectTab}
        trailing={covers && (
          <div className="room-panel__actions">
            {movable && <MovePanel card={view.panel} onMove={onMove} />}
            <IconButton icon="close" label="Close panel" onClick={view.closePanel} />
          </div>
        )}
      >
        {children}
      </Tabs>
    </aside>
  );
  return place === 'card' ? <div className="room-card-area">{content}</div> : content;
}

interface MoveProps {
  card: RefObject<HTMLElement | null>;
  onMove: (spot: CardSpot) => void;
}

/** The same corners can be reached by touch or keyboard without dragging. */
function MovePanel({ card, onMove }: MoveProps) {
  const place = (edge: 'top' | 'bottom', side: 'left' | 'right') => {
    const box = card.current;
    const area = box?.parentElement;
    if (!box || !area) return;
    onMove({
      right: side === 'left' ? area.clientWidth - box.offsetWidth - EDGE_PX : EDGE_PX,
      bottom: edge === 'top' ? area.clientHeight - box.offsetHeight - EDGE_PX : EDGE_PX,
    });
  };
  return (
    <Menu align="end" trigger={(props) => <IconButton {...props} icon="side-panel" label="Move panel" />}>
      <MenuItem onSelect={() => place('top', 'left')}>Top left</MenuItem>
      <MenuItem onSelect={() => place('top', 'right')}>Top right</MenuItem>
      <MenuItem onSelect={() => place('bottom', 'left')}>Bottom left</MenuItem>
      <MenuItem onSelect={() => place('bottom', 'right')}>Bottom right</MenuItem>
    </Menu>
  );
}

function Grip({ card, onMove }: MoveProps) {
  // Where the card was taken hold of, from its own lower right.
  const hold = useRef<{ pointerId: number; x: number; y: number } | null>(null);
  const take = (event: PointerEvent) => {
    if (event.button !== 0 || hold.current || !card.current) return;
    const { right, bottom } = card.current.getBoundingClientRect();
    hold.current = { pointerId: event.pointerId, x: right - event.clientX, y: bottom - event.clientY };
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const move = (event: PointerEvent) => {
    if (hold.current?.pointerId !== event.pointerId || !card.current?.parentElement) return;
    const { width, height } = card.current.getBoundingClientRect();
    const area = card.current.parentElement.getBoundingClientRect();
    onMove({
      right: within(area.right - event.clientX - hold.current.x, area.width - width),
      bottom: within(area.bottom - event.clientY - hold.current.y, area.height - height),
    });
  };
  return (
    <div
      className="room-grip"
      aria-hidden="true"
      onPointerDown={take}
      onPointerMove={move}
      onLostPointerCapture={(event) => {
        if (hold.current?.pointerId === event.pointerId) hold.current = null;
      }}
    />
  );
}

function within(value: number, room: number): number {
  return Math.round(Math.max(EDGE_PX, Math.min(value, room - EDGE_PX)));
}
