import { useEffect, useState } from 'react';
import { useParams, useSearchParams } from 'react-router-dom';

import { RoomNotice } from '@/components/room/room-notice';
import { useDirect } from '@/features/groups/session/use-direct';
import { ViewerRoom } from '@/features/viewer/components/viewer-room';
import { useSessionState } from '@/hooks/use-session-state';
import { contactName, friendName } from '@/lib/identity/contacts-store';
import { contactsStore, identityStore, presenceStore } from '@/lib/presence/presence-service';
import { takeInviteSecret } from '@/lib/storage/session-storage';

import { useRoomReturn } from './use-room-return';

export function ViewerRoute() {
  const { roomId = '' } = useParams();
  // The same link opened again in this tab loads no new page. It still is a new visit, and what it
  // holds has to leave the address bar.
  const [visit, setVisit] = useState(0);
  useEffect(() => {
    const reopened = () => { if (window.location.hash) setVisit((count) => count + 1); };
    window.addEventListener('hashchange', reopened);
    return () => window.removeEventListener('hashchange', reopened);
  }, []);
  return <ViewerForRoom key={`${roomId}/${visit}`} roomId={roomId} />;
}

function ViewerForRoom({ roomId }: { roomId: string }) {
  const destination = useRoomReturn();
  const [searchParams] = useSearchParams();
  const [viewerSecret] = useState(() => takeInviteSecret(roomId));
  const host = useHostCode(roomId);
  const { contacts } = useSessionState(contactsStore);
  const direct = useDirect(host);
  const { displayName, friendCode } = useSessionState(identityStore);
  // A guest has none, and opening a link does not make one.
  useEffect(() => { void identityStore.load(); }, []);
  if (!viewerSecret) {
    return (
      <RoomNotice
        icon="link"
        title="This link is incomplete"
        action={destination}
      >
        Open the whole link you were sent, or ask for it again.
      </RoomNotice>
    );
  }
  return (
    <ViewerRoom
      roomId={roomId}
      viewerSecret={viewerSecret}
      autoJoin={searchParams.get('access') === 'public'}
      host={contactName(contacts, host) ?? friendName(contacts, host) ?? null}
      onMessageHost={direct.state === 'active' ? direct.open : undefined}
      you={{ name: displayName ?? '', friendCode }}
      destination={destination}
    />
  );
}

/**
 * The friend whose room this is, or nothing. A link says nothing about who made it, and only pages
 * of the app itself learn which friends have a room. A room keeps its host, so the friend stays
 * known when the room ends or the server is out of reach.
 */
function useHostCode(roomId: string): string {
  const { friends } = useSessionState(presenceStore);
  const [host, setHost] = useState('');
  const seen = friends.find((friend) => friend.hosting?.roomId === roomId)?.code;
  if (seen && seen !== host) setHost(seen);
  return host;
}
