import { Fragment, useEffect, useMemo, useState, type ReactNode } from 'react';

import { RoomChat } from '@/components/room/room-chat';
import { RoomFrame } from '@/components/room/room-frame';
import { RoomMeta, TimeLeft } from '@/components/room/room-meta';
import { StageMessage } from '@/components/room/stage-message';
import { useRoomView } from '@/components/room/use-room-view';
import { Banner } from '@/components/ui/banner';
import { Button, IconButton } from '@/components/ui/button';
import { CopyButton } from '@/components/ui/copy-button';
import { Menu, MenuItem, MenuSeparator } from '@/components/ui/menu';
import { MAXIMUM_VIEWERS } from '@/config/room';
import { useBitrateHistory } from '@/hooks/use-bitrate-history';
import { usePageTitle } from '@/hooks/use-page-title';
import { useSessionState } from '@/hooks/use-session-state';
import { contactsStore, identityStore } from '@/lib/presence/presence-service';
import { loadRoomCaptureMode } from '@/lib/storage/session-storage';
import { CodecCapabilityService } from '@/lib/webrtc/codec-capability-service';

import { canCaptureScreen } from '../media/screen-capture-manager';
import { impliedSharingState } from '../session/capture-machine';
import { PresenterSession } from '../session/presenter-session';
import { shownLimit } from '../session/viewer-limit-machine';
import { useHosting } from '../session/use-hosting';
import { AccessButton } from './access-button';
import { JoinRequests } from './join-requests';
import { LocalPreview } from './local-preview';
import { SharingControls, StopSharing } from './presenter-bar';
import { PresenterDialogs, type PresenterDialogKind } from './presenter-dialogs';
import { PresenterNoticeBanner } from './presenter-notices';
import { PresenterPeople } from './presenter-people';
import { PresenterStats } from './presenter-stats';
import { presenterView, SERVER_LOST, uploadBitrate, type PresenterActionKind } from './presenter-view';
import { useMissingSound } from './use-missing-sound';

interface PresenterRoomProps {
  roomId: string;
  presenterSecret: string;
  viewerUrl: string;
  /** Where leaving goes. */
  destination: { label: string; go: () => void };
}

/** Your own room: share a screen, and see who watches. */
export function PresenterRoom({ roomId, presenterSecret, viewerUrl, destination }: PresenterRoomProps) {
  const session = useMemo(
    () => new PresenterSession(roomId, presenterSecret, viewerUrl, undefined, {
      captureMode: loadRoomCaptureMode(roomId) ?? undefined,
    }),
    [presenterSecret, roomId, viewerUrl],
  );
  const state = useSessionState(session);
  useEffect(() => {
    session.connect();
    // Nothing unmounts in a tab that is closed.
    const hide = () => session.rememberWayBack();
    window.addEventListener('pagehide', hide);
    return () => {
      window.removeEventListener('pagehide', hide);
      session.disconnect();
    };
  }, [session]);
  const { displayName } = useSessionState(identityStore);
  useEffect(() => {
    if (displayName) session.setDisplayName(displayName);
  }, [displayName, session]);
  useHosting({ roomId, viewerUrl, presenterSecret }, state);
  // Names in the lists are your own names for friends.
  useSessionState(contactsStore);

  const [open, setOpen] = useState<PresenterDialogKind>('none');
  const codecModes = useMemo(() => new CodecCapabilityService().supportedModes(), []);
  const { capture, connection, snapshot, notices, viewerLimit } = state;
  const canShare = useMemo(canCaptureScreen, []);
  const view = presenterView({
    capture, connection, signaling: state.signaling, receipt: state.receipt, statuses: state.peerStatuses,
    policy: snapshot?.accessPolicy ?? null, canShare,
  });
  const inside = view.kind !== 'away';
  const room = useRoomView({ chat: session.chat, inside, picture: view.kind === 'picture' });

  const connected = connection.kind === 'connected';
  const viewers = snapshot?.approvedViewers ?? [];
  const here = viewers.length === 0 ? 'Only you here' : `${viewers.length + 1} here`;
  const limit = shownLimit(viewerLimit, snapshot?.maximumViewers ?? MAXIMUM_VIEWERS);
  const waiting = inside ? snapshot?.pendingViewers ?? [] : [];
  const missingSound = useMissingSound(state);
  const bitrate = uploadBitrate(state.peerStatuses);
  const samples = useBitrateHistory(bitrate, roomId);
  usePageTitle(waiting.length > 0 ? `${waiting.length} waiting` : undefined, 'Your room');

  const leave = () => {
    session.leave();
    destination.go();
  };
  const invite = (lead: boolean, size: 'md' | 'lg' = 'md') => (
    <CopyButton secret label="Copy invite link" value={state.viewerUrl} variant={lead ? 'primary' : 'neutral'} size={size} />
  );
  const message = view.kind === 'picture' ? null : view.message;
  const actions: Record<PresenterActionKind, ReactNode> = {
    share: (
      <Button
        size="lg"
        variant="primary"
        icon="share-screen"
        disabled={!connected}
        onClick={() => void session.startSharing()}
      >
        Share screen
      </Button>
    ),
    resume: (
      <Button size="lg" variant="primary" disabled={!connected} onClick={() => void session.startSharing()}>
        Resume sharing
      </Button>
    ),
    'copy-invite': invite(false, 'lg'),
    retry: <Button size="lg" variant="primary" onClick={() => session.connect()}>Try again</Button>,
    'take-back': <Button size="lg" variant="primary" onClick={() => session.connect()}>Use this tab</Button>,
    reload: <Button size="lg" variant="primary" onClick={() => window.location.reload()}>Reload page</Button>,
    leave: (
      <Button size="lg" variant={message?.actions[0] === 'leave' ? 'primary' : 'neutral'} onClick={leave}>
        {destination.label}
      </Button>
    ),
  };
  const live = capture.kind === 'live' ? capture : null;
  const sharing = live !== null || capture.kind === 'paused';
  // Until something is shared the stage offers the link, also again when the picker closes.
  const invites = inside && (!canShare || impliedSharingState(capture) !== 'idle');
  return (
    <>
      <RoomFrame
        view={room}
        title="Your room"
        meta={inside && (
          <RoomMeta
            live={view.kind === 'picture' && view.live}
            phrase={view.phrase}
            control={snapshot && <AccessButton policy={snapshot.accessPolicy} onOpen={() => setOpen('access')} />}
          >
            {snapshot && (
              <>
                <span className="room-meta__fact">{here}</span>
                <TimeLeft until={snapshot.expiresAt} />
              </>
            )}
          </RoomMeta>
        )}
        actions={invites && invite(live !== null && viewers.length === 0)}
        menu={inside && (
          <Menu align="end" trigger={(props) => <IconButton {...props} icon="more" label="More" />}>
            <MenuItem icon="shield" disabled={!snapshot} onSelect={() => setOpen('access')}>Access</MenuItem>
            <MenuItem icon="info" disabled={!snapshot} onSelect={() => setOpen('details')}>Room details</MenuItem>
            <MenuSeparator />
            {/* Nobody is told when there is nothing to stop and nobody to leave behind. */}
            <MenuItem icon="leave" onSelect={() => (sharing || viewers.length > 0 ? setOpen('leave') : leave())}>
              Leave room
            </MenuItem>
            <MenuItem icon="close" danger onSelect={() => setOpen('close')}>Close room</MenuItem>
          </Menu>
        )}
        notices={inside && (
          <>
            {connection.kind === 'reconnecting' && (
              <Banner tone="warning">
                {SERVER_LOST}{live && viewers.length > 0 && ' Whoever is watching still sees your screen.'}
              </Banner>
            )}
            {notices.notice && (
              <PresenterNoticeBanner
                notice={notices.notice}
                snapshot={snapshot}
                onDismiss={() => session.dismissNotice()}
              />
            )}
            {waiting.length > 0 && (
              <JoinRequests
                people={waiting}
                full={viewers.length >= limit}
                connected={connected}
                answered={new Set(Object.values(notices.pending).map((action) => action.peerId))}
                onLetIn={(peerId) => session.approveViewer(peerId)}
                onDecline={(peerId) => session.rejectViewer(peerId)}
                onChangeLimit={() => setOpen('access')}
              />
            )}
          </>
        )}
        picture={live && { width: live.settings.width ?? 16, height: live.settings.height ?? 9 }}
        bar={inside && canShare ? {
          label: 'Sharing controls',
          note: missingSound,
          start: <SharingControls session={session} state={state} />,
          end: <StopSharing session={session} capture={capture} />,
        } : null}
        panel={inside ? {
          chat: <RoomChat log={session.chat} onSend={(text) => session.sendChat(text)} composer={room.composer} />,
          people: (
            <PresenterPeople
              you={state.displayName}
              snapshot={snapshot}
              limit={limit}
              statuses={state.peerStatuses}
              connected={connected}
              onRemove={(peerId) => session.kickViewer(peerId)}
              onOpenAccess={() => setOpen('access')}
            />
          ),
          stats: (
            <PresenterStats
              session={session}
              state={state}
              codecModes={codecModes}
              bitrate={bitrate}
              samples={samples}
            />
          ),
        } : null}
      >
        {/* The header may have no room for it, and is not there in theatre. */}
        <p role="status" className="sr-only">{inside && snapshot && here}</p>
        {live && (
          <LocalPreview
            stream={live.stream}
            pointer={state.pointer}
            adaptiveMotion={state.captureMode === 'motion' && state.qualityStrategy === 'adaptive'}
          />
        )}
        <StageMessage
          message={message}
          actions={message && message.actions.length > 0 && message.actions.map((kind) => (
            <Fragment key={kind}>{actions[kind]}</Fragment>
          ))}
        />
      </RoomFrame>
      <PresenterDialogs
        open={inside ? open : 'none'}
        session={session}
        snapshot={snapshot}
        viewerLimit={viewerLimit}
        connected={connected}
        sharing={sharing}
        onDone={() => setOpen('none')}
        onLeave={leave}
      />
    </>
  );
}
