import { useEffect, useMemo, useReducer, useState } from 'react';
import { useNavigate } from 'react-router-dom';

import { inviteCopyTransition } from '../session/invite-copy-machine';
import { Button } from '@/components/ui/button';
import {
  PUBLIC_ROOM_VIEWERS,
  isValidViewerLimit,
} from '@/config/room';
import { ChatPanel } from '@/components/room/chat-panel';
import {
  DIAGNOSTICS_HISTORY_WINDOW_MS,
  DiagnosticsPanel,
  type PeerDiagnosticsRow,
} from '@/components/room/diagnostics-panel';
import { RoomHeader } from '@/components/room/room-header';
import { roomMetaLine } from '@/components/room/room-meta';
import { RoomPanel } from '@/components/room/room-panel';
import { TheatreChat } from '@/components/room/theatre-chat';
import { useTheatreMode } from '@/hooks/use-theatre-mode';
import { useNow } from '@/hooks/use-now';
import { useSessionState } from '@/hooks/use-session-state';
import {
  announceHosting,
  ensurePresenceStarted,
  identityStore,
} from '@/lib/presence/presence-service';
import { loadRoomCaptureMode } from '@/lib/storage/session-storage';
import { CodecCapabilityService } from '@/lib/webrtc/codec-capability-service';
import { initialProfile } from '@/lib/webrtc/profiles';
import { formatRemaining } from '@/utils/format';
import { useBitrateHistory } from '@/hooks/use-bitrate-history';
import { BITRATE_HISTORY_WINDOW_MS, bitratePeak } from '@/lib/metrics/bitrate-history';
import { capacityDraftValue } from '../session/capacity-draft-machine';
import { impliedSharingState, type Capture } from '../session/capture-machine';
import type { RequestFailureReason } from '../session/notice-machine';
import { PresenterSession } from '../session/presenter-session';
import { PresenterSidebar } from './presenter-sidebar';
import { PresenterStage } from './presenter-stage';
import '../styles/presenter-console.css';
import '@/styles/room.css';

type PanelTab = 'chat' | 'diagnostics' | 'room';

interface PresenterWorkspaceProps {
  roomId: string;
  presenterSecret: string;
  viewerUrl: string;
}

export function PresenterWorkspace(props: PresenterWorkspaceProps) {
  const session = useMemo(
    () =>
      new PresenterSession(props.roomId, props.presenterSecret, props.viewerUrl, undefined, {
        captureMode: loadRoomCaptureMode(props.roomId) ?? undefined,
      }),
    [props.presenterSecret, props.roomId, props.viewerUrl],
  );
  const state = useSessionState(session);
  const identityDisplayName = useSessionState(identityStore).displayName;
  const now = useNow();
  const navigate = useNavigate();
  const [copy, dispatchCopy] = useReducer(inviteCopyTransition, { kind: 'idle' });
  const [confirmClose, setConfirmClose] = useState(false);
  const [panelTab, setPanelTab] = useState<PanelTab>('chat');
  const { theatre, toggleTheatre } = useTheatreMode();
  const [theatreChatOpen, setTheatreChatOpen] = useState(true);
  const codecModes = useMemo(() => new CodecCapabilityService().supportedModes(), []);

  useEffect(() => {
    session.connect();
    return () => session.disconnect();
  }, [session]);

  useEffect(() => {
    if (identityDisplayName) session.setDisplayName(identityDisplayName);
  }, [identityDisplayName, session]);

  useEffect(() => {
    if (copy.kind !== 'copied') return;
    const timer = window.setTimeout(() => dispatchCopy({ kind: 'reset', request: copy.request }), 2_000);
    return () => window.clearTimeout(timer);
  }, [copy]);

  const { capture } = state;
  const ended = capture.kind === 'ended';
  const connected = state.connection.kind === 'connected';
  const approvedViewers = state.snapshot?.approvedViewers ?? [];
  const pendingViewers = state.snapshot?.pendingViewers ?? [];
  const approvedViewerCount = approvedViewers.length;
  const busyViewerIds = new Set(Object.values(state.notices.pending).map((action) => action.peerId));
  // Friends see what this device is doing, not what the server last heard.
  const sharingState = impliedSharingState(capture);
  useEffect(() => {
    ensurePresenceStarted();
    if (!state.snapshot) return;
    if (ended) {
      announceHosting(null);
      return;
    }
    announceHosting({
      room: {
        roomId: props.roomId,
        viewerUrl: props.viewerUrl,
        viewerCount: approvedViewerCount,
        sharingState,
      },
      presenterSecret: props.presenterSecret,
    });
  }, [
    approvedViewerCount,
    props.presenterSecret,
    props.roomId,
    props.viewerUrl,
    sharingState,
    ended,
    state.snapshot,
  ]);
  useEffect(() => () => announceHosting(null), []);

  const statuses = Object.values(state.peerStatuses);
  const aggregateBitrate = statuses.reduce(
    (total, status) => total + (status.metrics?.bitrate ?? 0),
    0,
  );
  const bitrateHistory = useBitrateHistory(
    aggregateBitrate,
    props.roomId,
    DIAGNOSTICS_HISTORY_WINDOW_MS,
  );
  const sidebarHistory = bitrateHistory.filter(
    (sample) => sample.sampledAt >= now - BITRATE_HISTORY_WINDOW_MS,
  );
  const maximumViewers = state.snapshot?.maximumViewers ?? PUBLIC_ROOM_VIEWERS;
  const capacityDraft = capacityDraftValue(state.capacityDraft, state.snapshot?.maximumViewers ?? null);
  const parsedCapacity = Number(capacityDraft);
  const requestedProfile = initialProfile(state.captureMode);
  const connectedPeers = statuses.filter((peer) => peer.connectionState === 'connected');
  const directCount = connectedPeers.filter((status) => status.metrics?.candidatePath === 'direct').length;
  const relayCount = connectedPeers.filter((status) => status.metrics?.candidatePath === 'relay').length;
  const pathLabel = relayCount > 0 && directCount > 0 ? 'mixed'
    : relayCount > 0 ? 'relay' : directCount > 0 ? 'direct'
    : connectedPeers.length ? 'connected'
    : approvedViewerCount ? 'connecting' : 'waiting';
  const expiresIn = state.snapshot ? formatRemaining(state.snapshot.expiresAt, now) : null;
  const meta = roomMetaLine(
    props.roomId.slice(0, 8).toUpperCase(),
    pathLabel,
    approvedViewerCount + 1,
    expiresIn,
  );

  const peerRows: PeerDiagnosticsRow[] = approvedViewers.map((viewer) => {
    const status = state.peerStatuses[viewer.peerId];
    return {
      id: viewer.peerId,
      name: viewer.displayName || 'Unnamed viewer',
      path: status?.metrics?.candidatePath ?? 'unknown',
      rttMs: status?.metrics?.roundTripTimeMs ?? null,
      audio: status?.metrics?.audio,
      lossRatio: status?.metrics?.packetLossRatio ?? null,
      codec: status?.metrics?.codec ?? null,
      note: status?.lastAdaptationReason ?? null,
    };
  });

  const copyInvite = async () => {
    const request = Symbol();
    dispatchCopy({ kind: 'start', request });
    try {
      await navigator.clipboard.writeText(state.viewerUrl);
      dispatchCopy({ kind: 'success', request });
    } catch {
      dispatchCopy({ kind: 'blocked', request });
    }
  };

  const downloadDiagnostics = () => {
    const blob = new Blob([session.diagnosticsJson()], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = `clarity-diagnostics-${props.roomId}.json`;
    anchor.click();
    URL.revokeObjectURL(url);
  };

  const leaveRoom = () => {
    session.leave();
    void navigate('/');
  };

  if (ended) {
    return (
      <div className="app-shell presenter-console-shell">
        <section className="centered-state">
          <p className="eyebrow">Presenter session</p>
          <h1>This room has ended</h1>
          <p>Every viewer was disconnected and the invite link no longer works.</p>
          <a className="button button--secondary" href="/">Return home</a>
        </section>
      </div>
    );
  }

  return (
    <div className="room-shell presenter-room presenter-console-shell">
      <RoomHeader
        live={capture.kind === 'live'}
        paused={capture.kind === 'paused'}
        title="Your room"
        meta={meta}
      >
        {capture.kind === 'live' && (
          <Button variant="secondary" onClick={() => session.togglePointers()}>
            {state.pointer.kind === 'disabled' ? 'Pointers off' : 'Pointers on'}
          </Button>
        )}
        <Button
          className="room-copy"
          variant="secondary"
          disabled={!state.viewerUrl || copy.kind === 'copying'}
          onClick={() => void copyInvite()}
          aria-live="polite"
        >
          {copy.kind === 'copied' ? 'Copied!' : 'Copy invite'}
        </Button>
        <SharingControls capture={capture} connected={connected} session={session} />
        <Button
          variant="quiet"
          onClick={() => {
            if (theatre) setTheatreChatOpen((value) => !value);
            else {
              setPanelTab('chat');
              document.querySelector('.room-panel')?.scrollIntoView({ block: 'nearest' });
            }
          }}
        >
          Chat
        </Button>
        <button
          type="button"
          className={theatre ? 'room-theatre-toggle room-theatre-toggle--active' : 'room-theatre-toggle'}
          aria-pressed={theatre}
          onClick={toggleTheatre}
        >
          Theatre <kbd>T</kbd>
        </button>
        <Button
          variant="quiet"
          onClick={leaveRoom}
          title="Leave without closing the room. It stays open briefly so you can return."
        >
          Leave
        </Button>
        <Button variant="danger" onClick={() => setConfirmClose(true)}>Close room</Button>
      </RoomHeader>

      {copy.kind === 'manual' && (
        <div className="room-copy-fallback" role="status">
          <label htmlFor="manual-invite">Clipboard blocked. Select and copy this link.</label>
          <input id="manual-invite" type="text" autoComplete="off" spellCheck={false} readOnly value={state.viewerUrl}
            onFocus={(event) => event.currentTarget.select()}
            onClick={(event) => event.currentTarget.select()} />
          <Button onClick={() => dispatchCopy({ kind: 'reset', request: copy.request })}>Done</Button>
        </div>
      )}
      {confirmClose ? (
        <div className="room-confirm" role="alert">
          <span>Closing this room ends it for everyone watching.</span>
          <Button
            variant="danger"
            onClick={() => {
              setConfirmClose(false);
              session.endRoom();
            }}
          >
            Close room now
          </Button>
          <Button variant="quiet" onClick={() => setConfirmClose(false)}>Keep it open</Button>
        </div>
      ) : null}

      <div className={theatre ? 'room-layout room-layout--theatre' : 'room-layout'}>
        <div className="room-stage-column">
          <PresenterStage
            state={state}
            requestedProfile={requestedProfile}
            codecModes={codecModes}
            onSetPreferences={(preferences) => void session.setPreferences(preferences)}
            onChangeSource={() => void session.changeSource()}
            onDismissNotice={() => session.dismissNotice()}
          />
          {pendingViewers.length > 0 ? (
            <div className="room-prompts" role="region" aria-label="Join requests">
              {pendingViewers.map((viewer) => (
                <div className="join-prompt" key={viewer.peerId} role="alert">
                  <div className="join-prompt__who">
                    <strong>{viewer.displayName || 'Unnamed viewer'}</strong>
                    <span>
                      wants to join
                      {viewer.friendCode ? <> · <code>{viewer.friendCode}</code></> : null}
                    </span>
                  </div>
                  <div className="join-prompt__actions">
                    <Button
                      variant="primary"
                      onClick={() => session.approveViewer(viewer.peerId)}
                      disabled={
                        !connected ||
                        busyViewerIds.has(viewer.peerId) ||
                        approvedViewerCount >= maximumViewers
                      }
                    >
                      Approve
                    </Button>
                    <Button
                      variant="quiet"
                      onClick={() => session.rejectViewer(viewer.peerId)}
                      disabled={!connected || busyViewerIds.has(viewer.peerId)}
                    >
                      Deny
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          ) : null}
        </div>

        {!theatre ? (
          <RoomPanel
            tabs={[
              { id: 'chat', label: 'Chat' },
              { id: 'diagnostics', label: 'Diagnostics' },
              { id: 'room', label: 'Room' },
            ]}
            active={panelTab}
            onSelect={(id) => setPanelTab(id as PanelTab)}
            meta={`${approvedViewerCount + 1} here`}
          >
            {panelTab === 'chat' ? (
              <ChatPanel log={session.chat} onSend={(text) => session.sendChat(text)} />
            ) : panelTab === 'diagnostics' ? (
              <DiagnosticsPanel
                incomingBitrate={null}
                outgoingBitrate={aggregateBitrate}
                history={bitrateHistory}
                peers={peerRows}
                onExport={downloadDiagnostics}
              />
            ) : (
              <PresenterSidebar
                snapshot={state.snapshot}
                viewerUrl={state.viewerUrl}
                copyState={copy.kind === 'copied' ? 'copied' : 'idle'}
                capacityDraft={capacityDraft}
                capacityValid={isValidViewerLimit(parsedCapacity)}
                capacitySubmitting={state.capacityDraft.kind === 'submitting'}
                capacityError={
                  state.capacityDraft.kind === 'editing' && state.capacityDraft.error
                    ? capacityErrorCopy(state.capacityDraft.error)
                    : null
                }
                maximumViewers={maximumViewers}
                aggregateBitrate={aggregateBitrate}
                peakBitrate={Math.max(aggregateBitrate, bitratePeak(sidebarHistory))}
                bitrateHistory={sidebarHistory}
                statuses={statuses}
                directCount={directCount}
                relayCount={relayCount}
                expiresIn={expiresIn ?? 'Loading'}
                live={capture.kind === 'live'}
                ended={ended}
                connected={connected}
                busyViewerIds={busyViewerIds}
                onCopyInvite={() => void copyInvite()}
                onCapacityDraftChange={(value) => session.editCapacity(value)}
                onUpdateCapacity={() => {
                  if (isValidViewerLimit(parsedCapacity) && parsedCapacity !== maximumViewers) {
                    session.updateCapacity(parsedCapacity);
                  }
                }}
                onApproveViewer={(peerId) => session.approveViewer(peerId)}
                onRejectViewer={(peerId) => session.rejectViewer(peerId)}
                onRestartViewerIce={(peerId) => void session.restartViewerIce(peerId)}
                onRemoveViewer={(peerId) => session.kickViewer(peerId)}
              />
            )}
          </RoomPanel>
        ) : null}
      </div>

      {theatre && theatreChatOpen ? (
        <TheatreChat
          log={session.chat}
          onSend={(text) => session.sendChat(text)}
          onClose={() => setTheatreChatOpen(false)}
        />
      ) : null}

      <div className="sr-only" aria-live="polite">
        {state.snapshot?.accessPolicy === 'approvalRequired'
          ? `${pendingViewers.length} viewers waiting.`
          : 'Public link admission is active.'}{' '}
        {approvedViewerCount} viewers active. Signaling {state.signaling}.
      </div>
    </div>
  );
}

/**
 * The header's sharing buttons, one set per capture state. Pause and Stop act
 * locally and never wait for signaling; Share and Resume need the room.
 */
function SharingControls({
  capture,
  connected,
  session,
}: {
  capture: Capture;
  connected: boolean;
  session: PresenterSession;
}) {
  const stop = (
    <Button variant="secondary" onClick={() => void session.stopSharing()}>Stop sharing</Button>
  );
  switch (capture.kind) {
    case 'live':
      return (
        <>
          <Button variant="secondary" onClick={() => void session.pauseSharing()}>Pause</Button>
          {stop}
        </>
      );
    case 'suspending':
      return (
        <>
          <Button variant="secondary" disabled>
            {capture.target === 'paused' ? 'Pausing' : 'Pause'}
          </Button>
          <Button variant="secondary" disabled>
            {capture.target === 'idle' ? 'Stopping' : 'Stop sharing'}
          </Button>
        </>
      );
    case 'paused':
      return (
        <>
          <Button variant="primary" onClick={() => void session.startSharing()} disabled={!connected}>
            Resume sharing
          </Button>
          {stop}
        </>
      );
    case 'acquiring':
      return (
        <Button variant="primary" disabled>
          {capture.from === 'paused' ? 'Resuming' : 'Starting'}
        </Button>
      );
    case 'idle':
      return (
        <Button variant="primary" onClick={() => void session.startSharing()} disabled={!connected}>
          Share my screen
        </Button>
      );
    case 'ended':
      return null;
  }
}

function capacityErrorCopy(reason: RequestFailureReason): string {
  switch (reason) {
    case 'not-connected':
      return 'Not connected to the room. Apply again once it reconnects.';
    case 'invalid_capacity':
      return 'That limit is not allowed for this room.';
    default:
      return 'The limit was not updated. Try again.';
  }
}
