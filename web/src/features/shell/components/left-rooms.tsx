import { IconTile } from '@/components/ui/avatar';
import { Button, ButtonLink } from '@/components/ui/button';
import { NavRow } from '@/components/ui/nav-row';
import { useNow } from '@/hooks/use-now';
import { useSessionState } from '@/hooks/use-session-state';
import { closeLeftRoom, leftRooms } from '@/lib/rooms/left-rooms';
import type { LeftRoom } from '@/lib/rooms/left-rooms-machine';
import { timeInWords } from '@/utils/format';
import { Block } from './block';

/** The way back into a room of yours that is open without you. */
export function LeftRoomRow({ room }: { room: LeftRoom }) {
  const left = room.closesAt - useNow();
  return (
    <NavRow avatar={<IconTile icon="share-screen" tone="live" />} label="Your room is still open"
      caption={`It closes in ${timeInWords(left)} without you.`}
      actions={
        <span className="answers">
          <Button onClick={() => closeLeftRoom(room)}>Close room</Button>
          <ButtonLink to={'/present/' + room.id} variant="primary" aria-label="Go back to your room">Go back</ButtonLink>
        </span>} />
  );
}

/** The same for guests, who have no Home. */
export function LeftRooms() {
  const rooms = useSessionState(leftRooms);
  return rooms.length > 0 && <Block title="Happening now">{rooms.map(room => <LeftRoomRow key={room.id} room={room} />)}</Block>;
}
