import type { ReactNode } from 'react';
import { Link, useLocation } from 'react-router-dom';
import { Badge, RoomBadge } from '@/components/ui/badge';
import { Icon, type IconName } from '@/components/ui/icon';
import { groupsActivity, homeCount } from '@/features/groups/notifications';
import { useGroups } from '@/features/groups/session/groups-context';
import { arrival } from '@/features/groups/session/place-machine';
import { useFriendRequests } from '../lib/use-friend-requests';
import { useRoomsElsewhere } from '../lib/use-friends';

/** The first level of a phone. The groups tab stops at the list of channels. */
export function TabBar() {
  const { pathname } = useLocation();
  const { roster, place, places, go } = useGroups();
  const requests = useFriendRequests().length;
  const waiting = homeCount(roster, 0);
  const rooms = useRoomsElsewhere();
  const { unread, mentions } = groupsActivity(roster);
  const current = (path: string) => pathname === path ? 'page' as const : undefined;
  return (
    <nav className="tab-bar" aria-label="Tabs">
      <Link to="/" aria-current={current('/')}><Face icon="home" badge={waiting > 0 ? <Badge count={waiting} kind="waiting" /> : rooms && <RoomBadge />} rooms={rooms}>Home</Face></Link>
      <button type="button" aria-current={current('/groups')} onClick={() => {
        // Direct messages belong to Home, so this tab returns to the last group.
        const here = place.kind === 'conversation' || place.kind === 'voice' || place.kind === 'group' || place.kind === 'call' || place.kind === 'group-settings';
        go(here ? place : arrival(places, roster), { list: true });
      }}><Face icon="chat" badge={mentions > 0 ? <Badge count={mentions} kind="mention" /> : unread && <Badge count={1} kind="dot" />}>Groups</Face></button>
      <Link to="/friends" aria-current={current('/friends')}><Face icon="people" badge={<Badge count={requests} kind="request" />}>Friends</Face></Link>
      <Link to="/settings" aria-current={current('/settings')}><Face icon="settings">Settings</Face></Link>
    </nav>
  );
}

function Face({ icon, badge, rooms, children }: { icon: IconName; badge?: ReactNode; rooms?: string; children: string }) {
  return <>
    <span className="tab-bar__icon"><Icon name={icon} size={22} />{badge}</span>
    <span aria-hidden={rooms ? true : undefined}>{children}</span>
    {rooms && <span className="sr-only">{children}, {rooms}</span>}
  </>;
}
