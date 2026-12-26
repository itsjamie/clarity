import { Banner } from '@/components/ui/banner';
import { CopyButton } from '@/components/ui/copy-button';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { Select } from '@/components/ui/field';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import { VIEWER_LIMITS } from '@/config/room';
import type { RoomSnapshot } from '@/generated/protocol';
import { timeInWords } from '@/utils/format';

import type { RequestFailureReason } from '../session/notice-machine';
import type { PresenterSession } from '../session/presenter-session';
import { shownLimit, type ViewerLimitChange } from '../session/viewer-limit-machine';
import { audience, places } from './presenter-view';

export type PresenterDialogKind = 'none' | 'access' | 'details' | 'leave' | 'close';

interface PresenterDialogsProps {
  open: PresenterDialogKind;
  session: PresenterSession;
  snapshot: RoomSnapshot | null;
  viewerLimit: ViewerLimitChange;
  connected: boolean;
  /** Leaving ends more than the visit. */
  sharing: boolean;
  onDone: () => void;
  onLeave: () => void;
}

/** What the More menu of the room opens. */
export function PresenterDialogs({
  open, session, snapshot, viewerLimit, connected, sharing, onDone, onLeave,
}: PresenterDialogsProps) {
  switch (open) {
    case 'none':
      return null;
    case 'access':
      return snapshot && (
        <AccessDialog
          snapshot={snapshot}
          change={viewerLimit}
          connected={connected}
          onLimit={(limit) => session.setViewerLimit(limit)}
          onClose={onDone}
        />
      );
    case 'details':
      return snapshot && <DetailsDialog snapshot={snapshot} onClose={onDone} />;
    case 'leave':
      return (
        <ConfirmDialog
          title="Leave your room?"
          body={`${sharing ? 'Sharing stops. ' : ''}The room stays open for ${timeInWords(session.staysWithoutYou())}, so you can come back.`}
          confirm="Leave room"
          onCancel={onDone}
          onConfirm={onLeave}
        />
      );
    case 'close':
      return (
        <ConfirmDialog
          danger
          title="Close this room?"
          body="Everyone is disconnected and the link stops working."
          confirm="Close room"
          onCancel={onDone}
          onConfirm={() => {
            onDone();
            session.endRoom();
          }}
        />
      );
  }
}

function AccessDialog({ snapshot, change, connected, onLimit, onClose }: {
  snapshot: RoomSnapshot;
  change: ViewerLimitChange;
  connected: boolean;
  onLimit: (limit: number) => void;
  onClose: () => void;
}) {
  const limit = shownLimit(change, snapshot.maximumViewers);
  return (
    <Dialog title="Access" subtitle={audience(snapshot.accessPolicy)} onClose={onClose}>
      <SettingsGroup>
        <SettingsRow
          title="Viewer limit"
          description={places(snapshot.approvedViewers.length, limit)}
        >
          {(control) => (
            <Select
              {...control}
              size="md"
              className="presenter-limit"
              value={limit}
              disabled={!connected || change.kind === 'sending'}
              onChange={(event) => onLimit(Number(event.currentTarget.value))}
            >
              {VIEWER_LIMITS.map((count) => <option key={count}>{count}</option>)}
            </Select>
          )}
        </SettingsRow>
      </SettingsGroup>
      {change.kind === 'failed' && <Banner tone="error">{limitProblem(change.reason)}</Banner>}
    </Dialog>
  );
}

function limitProblem(reason: RequestFailureReason): string {
  switch (reason) {
    case 'not-connected':
      return 'Can’t reach the server. Try again in a moment.';
    case 'invalid_capacity':
      return 'This server does not allow that many viewers.';
    default:
      return 'Couldn’t change the limit. Try again.';
  }
}

const SHORT_TIME = new Intl.DateTimeFormat(undefined, { timeStyle: 'short' });

function DetailsDialog({ snapshot, onClose }: { snapshot: RoomSnapshot; onClose: () => void }) {
  return (
    <Dialog title="Room details" onClose={onClose}>
      <SettingsGroup>
        <SettingsRow title="Closes at">{SHORT_TIME.format(new Date(snapshot.expiresAt))}</SettingsRow>
        <SettingsRow title="Room ID" description={<code>{snapshot.roomId}</code>}>
          <CopyButton look="icon" label="Copy room ID" value={snapshot.roomId} />
        </SettingsRow>
      </SettingsGroup>
    </Dialog>
  );
}
