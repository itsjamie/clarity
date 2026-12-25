import { useState } from 'react';

import { Avatar } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/ui/dialog';
import { MenuItem } from '@/components/ui/menu';
import { NavRow } from '@/components/ui/nav-row';
import type { PeerSnapshot, RoomSnapshot } from '@/generated/protocol';

import { PRESENTER_NAME } from '../session/presenter-session';
import type { PresenterPeerStatus } from '../webrtc/presenter-connection-manager';
import { audience, places } from './presenter-view';
import { viewerConnection } from './viewer-connection';
import { viewerName } from './viewer-name';

interface PresenterPeopleProps {
  you: string;
  snapshot: RoomSnapshot | null;
  /** How many may watch at once. */
  limit: number;
  statuses: Readonly<Record<string, PresenterPeerStatus>>;
  /** The server hears a request to remove someone. */
  connected: boolean;
  onRemove: (peerId: string) => void;
  onOpenAccess: () => void;
}

/** Everyone in the room, the presenter first. */
export function PresenterPeople({
  you, snapshot, limit, statuses, connected, onRemove, onOpenAccess,
}: PresenterPeopleProps) {
  const [removing, setRemoving] = useState<PeerSnapshot | null>(null);
  const viewers = snapshot?.approvedViewers ?? [];
  // They may leave while the question is open.
  const asked = removing && viewers.some((viewer) => viewer.peerId === removing.peerId) ? removing : null;
  return (
    <div className="room-people">
      <NavRow
        avatar={<Avatar name={you} size={28} />}
        label={you}
        note="(you)"
        caption={you === PRESENTER_NAME ? undefined : 'Presenter'}
      />
      {viewers.map((viewer) => {
        const { words, tone } = viewerConnection(statuses[viewer.peerId]);
        const name = viewerName(viewer);
        return (
          <NavRow
            key={viewer.peerId}
            avatar={<Avatar name={name} size={28} />}
            label={name}
            caption={<span className="viewer-connection" data-tone={tone}>{words}</span>}
            menu={
              <MenuItem icon="person-remove" danger disabled={!connected} onSelect={() => setRemoving(viewer)}>
                Remove
              </MenuItem>
            }
          />
        );
      })}
      <div className="room-people__notes">
        {snapshot && (
          <>
            <p className="room-note">
              {audience(snapshot.accessPolicy)} {places(viewers.length, limit)}
            </p>
            <Button size="sm" onClick={onOpenAccess}>Change limit</Button>
          </>
        )}
      </div>
      {asked && (
        <ConfirmDialog
          danger
          title={`Remove ${viewerName(asked)}?`}
          body={snapshot?.accessPolicy === 'approvalRequired'
            ? 'They have to ask before they can come back.'
            : 'They can come back with the link. Close the room to keep everyone out.'}
          confirm="Remove"
          onCancel={() => setRemoving(null)}
          onConfirm={() => {
            setRemoving(null);
            onRemove(asked.peerId);
          }}
        />
      )}
    </div>
  );
}
