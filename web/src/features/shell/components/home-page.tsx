import { useId, useReducer } from 'react';
import { useNavigate } from 'react-router-dom';
import { Page } from '@/components/layout/page';
import { Avatar, IconTile } from '@/components/ui/avatar';
import { Badge } from '@/components/ui/badge';
import { Banner } from '@/components/ui/banner';
import { Button, IconButton } from '@/components/ui/button';
import type { IconName } from '@/components/ui/icon';
import { Icon } from '@/components/ui/icon';
import { NavRow } from '@/components/ui/nav-row';
import { Skeleton } from '@/components/ui/spinner';
import { callSentence, callsNow } from '@/features/groups/calls';
import { attention, directRows, markOf } from '@/features/groups/notifications';
import { useEnterCall, useGroups } from '@/features/groups/session/groups-context';
import { useLive } from '@/features/groups/session/live-context';
import { usePeerPresence } from '@/features/groups/session/peer-presence';
import { explainFailure } from '@/features/groups/session/errors';
import { onPhoneOrTablet } from '@/features/room-creation/sharing-problem';
import { usePhone } from '@/hooks/use-media';
import { useSessionState } from '@/hooks/use-session-state';
import { leftRooms } from '@/lib/rooms/left-rooms';
import { hereWords, roomWords } from '../lib/friend-rows';
import { toggleUnreadList } from '../lib/unread-list-machine';
import { useFriendRequests } from '../lib/use-friend-requests';
import { useFirstDirect, useFriends } from '../lib/use-friends';
import { Block } from './block';
import { SharingPill } from './friend-entry';
import { DirectRows } from './home-lists';
import { LeftRoomRow } from './left-rooms';
import { NameNotice } from './name-notice';
import { WaitingForYou } from './requests';
import { JoinRoom } from './room-guard';

const SUMMARY_SIZE = 8;

interface HomePageProps { onCreateRoom: () => void; onJoin: () => void; onSearch: () => void; onAddFriend: () => void }

/** Who waits for an answer, what is going on, and what you can start. */
export function HomePage({ onCreateRoom, onJoin, onSearch, onAddFriend }: HomePageProps) {
  const { roster, known, connection, code, call, nameOf, go, retry } = useGroups();
  const navigate = useNavigate();
  const enterCall = useEnterCall();
  const presenceOf = usePeerPresence();
  const phone = usePhone();
  const canCreate = !onPhoneOrTablet();
  const { rows: friends, rooms, connected } = useFriends();
  const left = useSessionState(leftRooms);
  const live = useLive();
  const requests = useFriendRequests();
  const directs = directRows(roster);
  const messages = directs.filter(group => group.direct!.state === 'incoming');
  const calls = callsNow(live.roster ?? [], code, call);
  // What is for you comes before what is only new.
  const news = attention(roster).map(item => ({ ...item, mark: markOf(item.channel, !!item.group.direct) }))
    .sort((a, b) => Number(a.mark.kind === 'unread') - Number(b.mark.kind === 'unread'));
  const [list, toggleList] = useReducer(toggleUnreadList, { kind: 'summary' });
  const extraId = useId();
  const expanded = list.kind === 'expanded';
  const unread = expanded ? news : news.slice(0, SUMMARY_SIZE);
  const more = news.length - SUMMARY_SIZE;
  const unreadRow = ({ group, channel, mark }: (typeof news)[number]) => {
    const peer = group.direct?.peer;
    return <NavRow key={channel.id} unread label={peer ? nameOf(peer) : channel.name} caption={peer ? 'Direct message' : group.name}
      avatar={peer ? <Avatar name={nameOf(peer)} presence={presenceOf(peer)} /> : <IconTile icon="hash" />} badge={<Badge {...mark} />}
      onClick={() => go(peer ? { kind: 'direct', groupId: group.id } : { kind: 'conversation', groupId: group.id, channelId: channel.id })} />;
  };
  // A phone has no sidebar, so the other direct messages are here too.
  const others = phone ? directs.filter(group => !messages.includes(group) && unread.every(item => item.group.id !== group.id)) : [];
  const firstDirect = useFirstDirect();
  const empty = [messages, requests, left, rooms, calls, news].every(list => list.length === 0);
  const groupless = known && roster.every(group => group.direct);
  const failed = connection.kind === 'failed' && connection.error !== 'disabled' && connection.error;
  // Nothing is quiet before everyone who could say something was heard.
  const quiet = empty && !failed && connected && (!!live.roster || connection.kind === 'failed');
  const yours = call.kind !== 'none' && call.kind !== 'failed';
  return (
    <Page title="Home" icon="home" actions={phone && <IconButton icon="search" label="Search" onClick={onSearch} />}>
      {failed && <Banner tone="error" action={<Button size="sm" onClick={retry}>Try again</Button>}>{explainFailure(failed)}</Banner>}
      <NameNotice />
      {empty && !known && connection.kind !== 'failed' && <div className="home-block"><div className="row-card">
        <Skeleton rows={3} avatar={36} label="Connecting to your groups" />
      </div></div>}
      {quiet && <p className="quiet">{groupless && friends.length === 0 ? 'Your friends’ rooms, calls and messages will appear here.'
        : yours ? 'Nothing else is going on. Open rooms, other calls and new messages show up here.'
        : 'It’s quiet right now. Open rooms, calls and new messages show up here.'}</p>}
      <WaitingForYou messages={messages} friends={requests} />
      {(left.length > 0 || rooms.length > 0 || calls.length > 0) && <Block title="Happening now">
        {left.map(room => <LeftRoomRow key={room.id} room={room} />)}
        {rooms.map(({ code: host, name, hosting }) => <NavRow key={host} avatar={<Avatar name={name} presence="online" />} label={name + '’s room'}
          caption={hosting.sharingState === 'idle' ? roomWords(hosting) : hereWords(hosting)}
          actions={<><SharingPill room={hosting} /><JoinRoom url={hosting.viewerUrl} name={name} /></>} />)}
        {calls.map(({ group, channel, people }) => <NavRow key={channel.id} avatar={<IconTile icon="speaker" tone="live" />}
          label={callSentence(people.map(nameOf), channel.name)} caption={group.name}
          actions={<Button aria-label={'Join the call in ' + channel.name} onClick={() => enterCall({ groupId: group.id, channelId: channel.id })}>Join</Button>} />)}
      </Block>}
      {news.length > 0 && <Block title="Unread">
        {news.slice(0, SUMMARY_SIZE).map(unreadRow)}
        {more > 0 && <>
          <Button variant="ghost" full icon={expanded ? 'arrow-up' : 'arrow-down'} aria-expanded={expanded} aria-controls={extraId} onClick={toggleList}>
            {expanded ? 'Show fewer conversations' : `Show ${more} more conversation${more === 1 ? '' : 's'}`}
          </Button>
          <div className="row-card__item" id={extraId} hidden={!expanded}>
            {expanded && news.slice(SUMMARY_SIZE).map(unreadRow)}
          </div>
        </>}
      </Block>}
      {others.length > 0 && <Block title="Direct messages"><DirectRows groups={others} /></Block>}
      <Block title="Start something">
        {canCreate && <Start icon="share-screen" first={quiet && !yours} label="Create a room" onClick={onCreateRoom}>Choose who can watch, then pick a screen or window.</Start>}
        <Start icon="link" first={quiet && !yours && !canCreate} label="Join with a link or code" onClick={onJoin}>Paste an invitation to a room or group.</Start>
        {phone && firstDirect && <Start icon="chat" label="Message a friend" onClick={() => void navigate('/friends')}>Pick someone and start writing.</Start>}
        {friends.length === 0 && <Start icon="person-add" label="Add a friend" onClick={onAddFriend}>Use their friend code to see when they’re online.</Start>}
        {groupless && <Start icon="people" label="Add a group" onClick={() => go({ kind: 'add' })}>Create or join a group for chats and calls.</Start>}
      </Block>
    </Page>
  );
}

/** Something to begin. The first of them stands out while nothing else does. */
function Start({ icon, first = false, label, onClick, children }: { icon: IconName; first?: boolean; label: string; onClick: () => void; children: string }) {
  return <NavRow avatar={<IconTile icon={icon} tone={first ? 'accent' : 'neutral'} />} label={label} caption={children} onClick={onClick}
    actions={<span className="home-go"><Icon name="chevron-right" /></span>} />;
}
