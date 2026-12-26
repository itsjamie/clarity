import { Avatar } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { NavRow } from '@/components/ui/nav-row';
import { GUEST_NAME } from '@/lib/chat/chat-log';

import type { ViewerSession, ViewerSessionState } from '../session/viewer-session';
import { YourName } from './your-name';

interface ViewerPeopleProps {
  session: ViewerSession;
  state: ViewerSessionState;
  host: string | null;
  suggestion: string;
}

/** The people this viewer knows to be here. The server tells viewers nothing about each other. */
export function ViewerPeople({ session, state, host, suggestion }: ViewerPeopleProps) {
  const { displayName, nameEditor } = state;
  const you = displayName ?? GUEST_NAME;
  const others = state.room?.othersWatching ?? 0;
  return (
    <div className="room-people">
      <NavRow
        avatar={<Avatar name={host ?? 'Presenter'} size={28} />}
        label={host ?? 'Presenter'}
        caption={host ? 'Presenter' : undefined}
      />
      <YourName session={session} editor={nameEditor} name={displayName} suggestion={suggestion}>
        {(edit) => (
          <NavRow
            avatar={<Avatar name={you} size={28} />}
            label={you}
            note="(you)"
            status={
              <Button {...edit} size="sm" variant="ghost">{displayName ? 'Change name' : 'Add your name'}</Button>
            }
          />
        )}
      </YourName>
      <div className="room-people__notes">
        {others > 0 && (
          <p className="room-note">
            {others === 1 ? '1 other person was' : `${others} others were`} watching when you joined.
          </p>
        )}
        <p className="room-note">The presenter can see your network address while you are connected.</p>
      </div>
    </div>
  );
}
