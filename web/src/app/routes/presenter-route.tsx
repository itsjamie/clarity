import { useState } from 'react';
import { useParams } from 'react-router-dom';

import { RoomNotice } from '@/components/room/room-notice';
import { PresenterRoom } from '@/features/presenter/components/presenter-room';
import { loadPresenterCredentials } from '@/lib/storage/session-storage';

import { useRoomReturn } from './use-room-return';

export function PresenterRoute() {
  const { roomId = '' } = useParams();
  return <PresenterForRoom key={roomId} roomId={roomId} />;
}

function PresenterForRoom({ roomId }: { roomId: string }) {
  const destination = useRoomReturn();
  // Kept for the visit. They are forgotten when the room ends, and the page then says so.
  const [credentials] = useState(() => loadPresenterCredentials(roomId));
  if (!credentials) {
    return (
      <RoomNotice icon="leave" title="This room isn’t open here" action={destination}>
        A room can only be run from the browser that opened it, until it ends.
      </RoomNotice>
    );
  }
  return <PresenterRoom roomId={roomId} {...credentials} destination={destination} />;
}
