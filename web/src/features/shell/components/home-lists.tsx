import { useLocation } from 'react-router-dom';
import { Avatar } from '@/components/ui/avatar';
import { Badge } from '@/components/ui/badge';
import { IconButton } from '@/components/ui/button';
import { NavRow, NavSection } from '@/components/ui/nav-row';
import { Skeleton } from '@/components/ui/spinner';
import { StatusIcon } from '@/components/ui/status-icon';
import type { GroupSnapshot } from '@/generated/protocol';
import { ConversationRow } from '@/features/groups/components/conversation-row';
import { directRows } from '@/features/groups/notifications';
import { useGroups } from '@/features/groups/session/groups-context';
import { useLive } from '@/features/groups/session/live-context';
import { usePeerPresence } from '@/features/groups/session/peer-presence';
import { groupOf } from '@/features/groups/session/place-machine';
import { useFirstDirect, useFriends } from '../lib/use-friends';
import { FriendEntry } from './friend-entry';

/** Direct messages: requests first, then conversations, then ended ones. */
export function DirectList() {
  const { roster, known, connection } = useGroups();
  const rows = directRows(roster);
  const first = useFirstDirect();
  // Why there are none is said where the groups would be.
  if (!known && connection.kind === 'failed') return null;
  return (
    <NavSection title="Direct messages" note={known && rows.length === 0 && !first && 'Choose a friend or group member to message.'}>
      {!known && <div aria-hidden="true"><Skeleton rows={3} avatar={24} /></div>}
      {first && <NavRow dimmed icon="chat" label="Message a friend" to="/friends" />}
      <DirectRows groups={rows} size={24} />
    </NavSection>
  );
}

/** A row for each of these direct messages. */
export function DirectRows({ groups, size }: { groups: GroupSnapshot[]; size?: 24 }) {
  const { place, nameOf, go } = useGroups();
  const { pathname } = useLocation();
  const presenceOf = usePeerPresence();
  const current = pathname === '/groups' ? groupOf(place) : undefined;
  return groups.map(group => {
    const { peer, state } = group.direct!;
    const name = nameOf(peer);
    const row = { label: name, selected: group.id === current, onClick: () => go({ kind: 'direct', groupId: group.id }) };
    const channel = state === 'active' && group.channels.find(item => item.kind === 'text');
    if (channel) return <ConversationRow key={group.id} {...row} direct channel={channel} avatar={<Avatar name={name} size={size} presence={presenceOf(peer)} />} />;
    const avatar = <Avatar name={name} size={size} />;
    if (state === 'incoming') return <NavRow key={group.id} {...row} unread avatar={avatar} caption="Message request" badge={<Badge count={1} kind="request" />} />;
    return <NavRow key={group.id} {...row} avatar={avatar} dimmed={state === 'archived'}
      status={state === 'outgoing' ? <StatusIcon icon="clock" label="Waiting for an answer" /> : state === 'archived' && <StatusIcon icon="archive" label="Ended" />} />;
  });
}

/** Friends: in a room first, then online, then by when they were last seen. */
export function FriendList({ onAdd }: { onAdd: () => void }) {
  const { rows } = useFriends();
  // The groups may still show that some of them are here.
  const untold = useLive().untold && rows.length > 0 && rows.every(row => row.presence === 'none');
  const add = 'Add a friend';
  return (
    <NavSection title="Friends" action={rows.length > 0 && <IconButton icon="plus" size="sm" label={add} onClick={onAdd} />}
      note={untold && 'You’ll see who is online once you’re connected.'}>
      {rows.length === 0 && <NavRow dimmed icon="person-add" label={add} onClick={onAdd} />}
      {rows.map(row => <FriendEntry key={row.code} short row={row} />)}
    </NavSection>
  );
}
