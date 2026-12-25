import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { Dialog } from '@/components/ui/dialog';
import { callTarget } from '@/features/groups/session/call-state';
import { useGroupsSession, useNames } from '@/features/groups/session/groups-context';
import { CreateRoomForm, type SubmitRoom } from '@/features/room-creation/components/create-room-form';
import { LeaveCall } from './room-guard';

export function CreateRoomDialog({ onClose, onCreated }: {
  /** Nothing is created after this, also when the server was already asked. */
  onClose: () => void;
  /** The room was created and the app has moved to it. */
  onCreated: () => void;
}) {
  const session = useGroupsSession();
  const { nameOf } = useNames();
  // What creates the room, while it waits for an answer about the call. Asking
  // before the room exists leaves none behind when the user stays.
  const [waiting, setWaiting] = useState<SubmitRoom>();
  return <>
    <CreateRoomForm nameOf={nameOf} onCreated={onCreated} onSubmit={create => {
      if (callTarget(session.getSnapshot().call)) setWaiting(() => create);
      else create();
    }}>
      {({ fields, create }) => (
        <Dialog title="Create a room" subtitle={create && 'You choose what to share once it is open.'} onClose={onClose}
          footer={create && <><Button size="lg" onClick={onClose}>Cancel</Button>{create}</>}>
          {fields}
        </Dialog>
      )}
    </CreateRoomForm>
    {waiting && <LeaveCall reason="open" onStay={() => setWaiting(undefined)} onLeave={() => {
      setWaiting(undefined);
      waiting(() => session.leaveCall());
    }} />}
  </>;
}
