import { Link, useOutletContext } from 'react-router-dom';

import logo from '@/assets/clarity-logo.svg';
import { useSessionState } from '@/hooks/use-session-state';
import {
  contactsStore,
  presenceStore,
} from '@/lib/presence/presence-service';
import {
  friendRows,
  initials,
  liveRooms,
  type FriendRow,
} from '@/features/shell/lib/friend-rows';
import type { ShellOutletContext } from './shell-route';

export function HomeRoute() {
  const { openCreateRoom } = useOutletContext<ShellOutletContext>();
  const contacts = useSessionState(contactsStore);
  const presence = useSessionState(presenceStore);
  const rooms = liveRooms(friendRows(contacts.contacts, presence.friends));

  return (
    <div className="shell-page shell-home">
      <header className="shell-home__heading">
        <h1>Live rooms</h1>
        <span className="presence-label" data-status={presence.status}>
          {presence.status === 'ready' ? 'Connected' :
           presence.status === 'reconnecting' ? 'Reconnecting' :
           presence.status === 'failed' || presence.status === 'closed' ? 'Offline' : 'Connecting'}
        </span>
      </header>
      {rooms.length === 0 ? (
        <div className="shell-empty">
          <div className="shell-empty__beacon" aria-hidden="true"><img src={logo} alt="" /></div>
          <h2>{presence.status === 'ready' ? 'Nothing live yet' : 'Friend rooms unavailable'}</h2>
          <p>{presence.status === 'ready'
            ? 'Share your screen in a room, or add friends to see when they go live.'
            : 'Your friends’ rooms will appear here when Clarity connects. You can still try an invite link.'}</p>
          <div className="shell-empty__actions">
            <button type="button" className="shell-button shell-button--accent" onClick={openCreateRoom}>
              Create room
            </button>
            <Link to="/friends" className="shell-button shell-button--ghost">Add a friend</Link>
          </div>
        </div>
      ) : (
        <div className="shell-home__cards">
          {rooms.map((row) =>
            row.hosting!.sharingState === 'live' ? (
              <LiveCard key={row.code} row={row} />
            ) : (
              <IdleCard key={row.code} row={row} />
            ),
          )}
        </div>
      )}
    </div>
  );
}

function LiveCard({ row }: { row: FriendRow }) {
  const hosting = row.hosting!;
  return (
    <article className="room-card room-card--live">
      <div className="room-card__preview">
        <span className="room-card__live-pill">
          <i className="pulse-dot" aria-hidden="true" />
          LIVE
        </span>
      </div>
      <div className="room-card__body">
        <div className="room-card__copy">
          <strong>{row.name} is sharing</strong>
          <span>
            {hosting.viewerCount === 0
              ? 'Nobody watching yet'
              : `${hosting.viewerCount} ${hosting.viewerCount === 1 ? 'viewer' : 'viewers'} watching`}
          </span>
        </div>
        <a className="shell-button shell-button--accent" href={hosting.viewerUrl}>
          Join
        </a>
      </div>
    </article>
  );
}

function IdleCard({ row }: { row: FriendRow }) {
  const hosting = row.hosting!;
  const paused = hosting.sharingState === 'paused';
  return (
    <article className="room-card room-card--idle">
      <span className="friend-row__avatar friend-row__avatar--large" aria-hidden="true">
        {initials(row.name)}
      </span>
      <div className="room-card__copy">
        <strong>{row.name}'s room</strong>
        <span>
          {paused ? 'Sharing paused' : 'Open, nobody sharing yet'}
          {hosting.viewerCount > 0 ? ` · ${hosting.viewerCount + 1} here` : ''}
        </span>
      </div>
      <a className="shell-button shell-button--ghost" href={hosting.viewerUrl}>
        Join
      </a>
    </article>
  );
}
