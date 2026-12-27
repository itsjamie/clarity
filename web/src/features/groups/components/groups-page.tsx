import { useEffect, useLayoutEffect, useRef } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { Banner } from '@/components/ui/banner';
import { Page } from '@/components/layout/page';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { useBack } from '@/hooks/use-back';
import { usePhone } from '@/hooks/use-media';
import { conversationKey } from '../session/channel-machine';
import { lacksGroups } from '../session/connection-machine';
import { entryOf, useEnterCall, useGroups, useGroupsSession } from '../session/groups-context';
import { addsFirstGroup, type Label } from '../session/place-machine';
import { ConversationPane } from './conversation/conversation-pane';
import { DirectPane } from './conversation/direct-pane';
import { GroupPane } from './conversation/group-pane';
import { GroupsNeeded } from './groups-needed';
import { AddGroup } from './settings/add-group';
import { GroupSettings } from './settings/group-settings';
import { ReviewInvitation } from './settings/review-invitation';

/** The place someone is at in groups. The browser history only holds the
 * number of a visit, so this follows it, and picks a place when that number
 * says nothing. */
export function GroupsPage() {
  const session = useGroupsSession();
  const { known, unavailable, place, places, nameOf, go } = useGroups();
  const navigate = useNavigate();
  const phone = usePhone();
  const { visit, list } = entryOf(useLocation().state);

  useEffect(() => session.watch(), [session]);

  useLayoutEffect(() => {
    if (known && (visit === undefined || !session.revisit(visit))) go(undefined, { replace: true, list: phone });
  }, [go, known, phone, session, visit]);

  // A place that the user gave up leaves nothing to explain, so go on from it.
  const before = useRef(place);
  useEffect(() => {
    const last = before.current;
    before.current = place;
    const now = session.getSnapshot().places;
    if (!known || now.place.kind !== 'none' || now.loss) return;
    if (last.kind === 'direct') void navigate('/', { replace: true });
    else go(undefined, { replace: true, list: phone });
  }, [go, known, navigate, phone, place, session]);

  if (phone && !unavailable && (list || visit === undefined)) return null;
  return <>
    {places.loss && place.kind !== 'none' && <Banner tone="warning" action={<Button size="sm" onClick={session.dismissLoss}>OK</Button>}>{lossOf(places.loss, nameOf)}</Banner>}
    <Pane />
  </>;
}

function Pane() {
  const { known, unavailable, connection, roster, place, places, group, go, atCall } = useGroups();
  const enterCall = useEnterCall();
  const navigate = useNavigate();
  const phone = usePhone();
  // Direct messages are listed on Home.
  const back = useBack(() => { if (place.kind === 'direct') void navigate('/', { replace: true }); else go(place, { list: true, replace: true }); });
  const onBack = phone ? back : undefined;
  // Both say why.
  if (lacksGroups(connection)) return <AddGroup />;
  if (unavailable) return <Page title="Groups" icon="chat"><GroupsNeeded /></Page>;
  if (!known) return <div className="page"><div className="page__scroll"><div className="page__column"><GroupsNeeded rows={6} /></div></div></div>;
  if (place.kind === 'none') return places.loss ? <Gone loss={places.loss} onBack={onBack} /> : null;
  if (place.kind === 'add') return <AddGroup onBack={addsFirstGroup(place, roster) ? undefined : onBack} />;
  if (place.kind === 'invitation') return <ReviewInvitation key={place.code} code={place.code} />;
  if (atCall || place.kind === 'call' || !group) return null;
  switch (place.kind) {
    case 'group': return <GroupPane key={group.id} group={group} onBack={onBack} />;
    case 'voice': {
      const channel = group.channels.find(item => item.id === place.channelId);
      if (!channel) return null;
      const join = () => enterCall({ groupId: group.id, channelId: channel.id });
      return <Page key={channel.id} title={channel.name} context={group.name} icon="speaker" onBack={onBack}>
        <EmptyState icon="speaker" title="Voice channel" actions={group.voiceEnabled &&
          <Button size="lg" variant="primary" onClick={join}>Join call</Button>}>
          {group.voiceEnabled ? 'You’ll join with your microphone muted.' : 'Calls aren’t available on this server.'}
        </EmptyState>
      </Page>;
    }
    case 'direct': return <DirectPane group={group} onBack={onBack} />;
    case 'group-settings': return <GroupSettings key={group.id + place.section} group={group} section={place.section} onBack={back} />;
    case 'conversation': {
      const channel = group.channels.find(item => item.id === place.channelId);
      return channel ? <ConversationPane key={conversationKey(place)} group={group} channel={channel} onBack={onBack} /> : null;
    }
  }
}

/** Stands where someone else took away the place, and everything around it. */
function Gone({ loss, onBack }: { loss: Label; onBack?: () => void }) {
  const session = useGroupsSession();
  const { nameOf } = useGroups();
  const navigate = useNavigate();
  const person = loss.kind === 'person';
  return <Page title={person ? nameOf(loss.code) : loss.name} onBack={onBack}>
    <div role="alert">
      <EmptyState icon="lock" title={person ? 'This conversation is gone' : 'You’re no longer in this group'} actions={
        <Button size="lg" variant="primary" onClick={() => {
          session.dismissLoss();
          void navigate('/', { replace: true });
        }}>Go to Home</Button>}>
        {person ? 'The request was withdrawn or declined, or the conversation ended.' : 'You were removed, or the group was deleted.'}
      </EmptyState>
    </div>
  </Page>;
}

/** What to say after a place is gone and another one took over. */
function lossOf(loss: Label, nameOf: (code: string) => string) {
  if (loss.kind === 'channel') return '#' + loss.name + ' was deleted.';
  return loss.kind === 'group' ? 'You’re no longer in ' + loss.name + '.' : 'Your conversation with ' + nameOf(loss.code) + ' is gone.';
}
