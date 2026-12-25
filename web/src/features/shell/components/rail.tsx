import { useId, type ReactElement, type Ref } from 'react';
import { Link, useLocation } from 'react-router-dom';
import logo from '@/assets/clarity-logo.svg';
import { Avatar } from '@/components/ui/avatar';
import { Badge, RoomBadge } from '@/components/ui/badge';
import { Icon } from '@/components/ui/icon';
import { Tooltip } from '@/components/ui/tooltip';
import { groupActivity, homeCount } from '@/features/groups/notifications';
import { lacksGroups } from '@/features/groups/session/connection-machine';
import { useGroups } from '@/features/groups/session/groups-context';
import { entrance } from '@/features/groups/session/place-machine';
import { usePhone } from '@/hooks/use-media';
import { useFriendRequests } from '../lib/use-friend-requests';
import { useRoomsElsewhere } from '../lib/use-friends';

/** The way to Home and to each group, always in the same place. A phone shows
 * it only beside the channels of a group, and has Home among its tabs. */
export function Rail() {
  const { roster, place, places, group: current, connection, go } = useGroups();
  const { pathname } = useLocation();
  const phone = usePhone();
  const requests = useFriendRequests().length;
  const inGroups = pathname === '/groups';
  const home = pathname === '/' || pathname === '/friends' || (inGroups && place.kind === 'direct');
  // On a server without groups, that page stands for all of them.
  const adding = inGroups && (place.kind === 'add' || place.kind === 'invitation' || lacksGroups(connection));
  const waiting = homeCount(roster, requests);
  const rooms = useRoomsElsewhere();
  return (
    <nav className="rail" aria-label="Main navigation">
      {!phone && <>
        <Tile label="Home" current={home} unread={waiting > 0} badge={waiting > 0 && <Badge count={waiting} kind="waiting" />} rooms={rooms}>
          {props => <Link {...props} to="/">{home ? <img src={logo} alt="" /> : <Mark />}</Link>}
        </Tile>
        <hr />
      </>}
      <ul className="rail__groups">
        {roster.filter(group => !group.direct).map(group => {
          const { unread, mentions } = groupActivity(group);
          return (
            <li key={group.id}>
              <Tile label={group.name} current={inGroups && group.id === current?.id} unread={unread}
                badge={mentions > 0 ? <Badge count={mentions} kind="mention" /> : unread && <span className="sr-only">Unread</span>}>
                {props => <button type="button" {...props} onClick={() => go(entrance(group, places.channels[group.id]), { list: phone })}>
                  <Avatar name={group.name} size={44} />
                </button>}
              </Tile>
            </li>
          );
        })}
        <li>
          <Tile label="Add a group" current={adding}>
            {props => <button type="button" {...props} onClick={() => go({ kind: 'add' })}><Icon name="plus" size={22} /></button>}
          </Tile>
        </li>
      </ul>
    </nav>
  );
}

/** The logo without its colors, for when you are somewhere else. */
function Mark() {
  return (
    <svg viewBox="0 0 64 64" width="36" height="36" fill="currentColor" aria-hidden="true">
      <path d="M50 19a22 22 0 1 0-36 25l-2 10q-.3 1.6 1.3 1.1L25 52a22 22 0 0 0 25-9l-8-5.5a12.5 12.5 0 1 1 0-13Z" />
      <circle cx="48" cy="31" r="5" />
    </svg>
  );
}

interface TileProps { className: string; 'aria-label': string; 'aria-current'?: 'page'; 'aria-describedby'?: string }

/** Its name says what goes on there. A number takes the place of that mark. */
function Tile({ label, current, unread = false, badge, rooms, children }: {
  label: string; current: boolean; unread?: boolean; badge?: React.ReactNode; rooms?: string; children: (props: TileProps) => ReactElement<{ ref?: Ref<HTMLElement> }>;
}) {
  const id = useId();
  const name = rooms ? label + ', ' + rooms : label;
  return (
    <span className="rail__item" data-current={current || undefined} data-unread={unread || undefined}>
      <Tooltip label={name} side="right">
        {children({ className: 'rail__tile', 'aria-label': name, 'aria-current': current ? 'page' : undefined, 'aria-describedby': badge ? id : undefined })}
      </Tooltip>
      {badge ? <span id={id} className="rail__badge">{badge}</span> : rooms && <span className="rail__badge"><RoomBadge /></span>}
    </span>
  );
}
