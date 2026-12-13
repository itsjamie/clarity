import { framePoint, type DisplayMode } from '@/components/room/video-geometry';
import { StagePointer } from '@/components/room/stage-pointer';
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ChangeEvent,
  type CSSProperties,
  type FormEvent,
  type KeyboardEvent,
} from 'react';
import { useNavigate } from 'react-router-dom';

import { AppHeader } from '@/components/layout/app-header';
import { Button } from '@/components/ui/button';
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
import { loadAppSettings, saveAppSettings } from '@/lib/settings/app-settings';
import { useBitrateHistory } from '@/hooks/use-bitrate-history';
import { useNow } from '@/hooks/use-now';
import { useSessionState } from '@/hooks/use-session-state';
import { formatRemaining } from '@/utils/format';
import { draftDisplayName } from '../session/name-editor-machine';
import { describeViewerPhase, type ViewerEndReason } from '../session/viewer-machine';
import { ViewerSession } from '../session/viewer-session';
import '@/styles/room.css';

type PanelTab = 'chat' | 'diagnostics';

export function ViewerExperience({
  roomId,
  viewerSecret,
  autoJoin,
}: {
  roomId: string;
  viewerSecret: string;
  autoJoin: boolean;
}) {
  const session = useMemo(() => new ViewerSession(roomId, viewerSecret), [roomId, viewerSecret]);
  const navigate = useNavigate();
  const state = useSessionState(session);
  const now = useNow();
  const [joinName, setJoinName] = useState('');
  const [displayMode, setDisplayMode] = useState<DisplayMode>('fit');
  const [zoom, setZoom] = useState(1);
  const [panelTab, setPanelTab] = useState<PanelTab>('chat');
  const { theatre, toggleTheatre, exitTheatre } = useTheatreMode();
  const [theatreChatOpen, setTheatreChatOpen] = useState(true);
  const [muted, setMuted] = useState(() => loadAppSettings().viewerMuted);
  const [volume, setVolume] = useState(() => loadAppSettings().viewerVolume);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [sourceSize, setSourceSize] = useState({ width: 0, height: 0 });
  const videoRef = useRef<HTMLVideoElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const viewportRef = useRef<HTMLDivElement>(null);
  const bitrateHistory = useBitrateHistory(
    state.metrics?.bitrate ?? 0,
    roomId,
    DIAGNOSTICS_HISTORY_WINDOW_MS,
  );

  useEffect(() => () => session.disconnect(), [session]);
  useEffect(() => {
    if (autoJoin) session.requestAccess(null);
  }, [autoJoin, session]);
  useEffect(() => {
    const video = videoRef.current;
    if (!video || !state.stream) return;
    video.srcObject = state.stream;
    const attemptPlayback = async () => {
      try {
        await video.play();
      } catch (error) {
        const blocked = error instanceof DOMException && error.name === 'NotAllowedError';
        if (!blocked || video.muted) return;
        // The browser refused unmuted autoplay (no gesture on this origin
        // yet). Fall back to muted so the share still appears; this is not
        // saved as the user's preference, and clicking unmute is itself the
        // gesture that lets audio through.
        setMuted(true);
        video.muted = true;
        try {
          await video.play();
        } catch {
          // Still blocked: the muted autoplay attribute retries once frames
          // arrive, so there is nothing further to do here.
        }
      }
    };
    void attemptPlayback();
    const stream = state.stream;
    const confirm = () => {
      if (video.srcObject === stream && video.videoWidth > 0) session.receivedFrame(stream);
    };
    if (typeof video.requestVideoFrameCallback === 'function') {
      const ticket = video.requestVideoFrameCallback(confirm);
      return () => video.cancelVideoFrameCallback(ticket);
    }
    video.addEventListener('loadeddata', confirm, { once: true });
    return () => video.removeEventListener('loadeddata', confirm);
  }, [session, state.stream]);
  useEffect(() => {
    if (!videoRef.current) return;
    videoRef.current.muted = muted;
    videoRef.current.volume = volume / 100;
    // state.stream is a dependency because the video element mounts with the
    // stage: without it, a session that negotiates after mount would keep the
    // element's default volume instead of the stored preference.
  }, [muted, volume, state.stream]);
  useEffect(() => {
    const updateFullscreenState = () => setIsFullscreen(document.fullscreenElement === stageRef.current);
    document.addEventListener('fullscreenchange', updateFullscreenState);
    return () => document.removeEventListener('fullscreenchange', updateFullscreenState);
  }, []);

  const requestAccess = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    session.requestAccess(draftDisplayName(joinName));
  };
  const saveDisplayName = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    session.saveDisplayName();
  };
  const toggleFullscreen = async () => {
    if (document.fullscreenElement) {
      await document.exitFullscreen?.();
    } else if (stageRef.current?.requestFullscreen) {
      await stageRef.current.requestFullscreen();
    }
  };
  const leaveSession = () => {
    session.disconnect();
    void navigate('/');
  };
  const changeVolume = (event: ChangeEvent<HTMLInputElement>) => {
    const value = Number(event.target.value);
    setVolume(value);
    setMuted(false);
    saveAppSettings({ viewerVolume: value, viewerMuted: false });
  };
  const toggleMuted = () => {
    const next = !muted;
    setMuted(next);
    saveAppSettings({ viewerMuted: next });
  };
  const focusPoint = useRef<{ x: number; y: number } | null>(null);
  const lastDraw = useRef(-Infinity);
  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    const video = videoRef.current;
    if (!viewport || !video) return;
    const focus = focusPoint.current;
    if (displayMode === 'pixel' && focus) {
      viewport.scrollLeft = focus.x * video.clientWidth - viewport.clientWidth / 2;
      viewport.scrollTop = focus.y * video.clientHeight - viewport.clientHeight / 2;
      focusPoint.current = null;
    }
  }, [displayMode, zoom, sourceSize]);

  // Match the native room shortcut even when the viewport has lost focus.
  useEffect(() => {
    if (state.phase.kind !== 'admitted') return;
    const fit = (event: globalThis.KeyboardEvent) => {
      if (event.defaultPrevented || event.key.toLowerCase() !== 'f' ||
          event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
      if (event.target instanceof HTMLElement &&
          (event.target.isContentEditable || event.target.closest('input, textarea, select, dialog, [role="dialog"]'))) return;
      event.preventDefault();
      setDisplayMode('fit');
      setZoom(1);
    };
    window.addEventListener('keydown', fit);
    return () => window.removeEventListener('keydown', fit);
  }, [state.phase.kind]);

  const panWithKeyboard = (event: KeyboardEvent<HTMLDivElement>) => {
    if (displayMode !== 'pixel' || !viewportRef.current) return;
    const distance = event.shiftKey ? 160 : 48;
    const directions: Partial<Record<string, [number, number]>> = {
      ArrowLeft: [-distance, 0],
      ArrowRight: [distance, 0],
      ArrowUp: [0, -distance],
      ArrowDown: [0, distance],
    };
    const delta = directions[event.key];
    if (!delta) return;
    event.preventDefault();
    viewportRef.current.scrollBy({ left: delta[0], top: delta[1], behavior: 'smooth' });
  };
  const openChat = () => {
    if (theatre) setTheatreChatOpen((value) => !value);
    else setPanelTab('chat');
  };
  const openDiagnostics = () => {
    exitTheatre();
    setPanelTab('diagnostics');
  };

  const videoStyle = {
    '--source-width': `${Math.max(sourceSize.width, 1) * zoom}px`,
    '--source-height': `${Math.max(sourceSize.height, 1) * zoom}px`,
  } as CSSProperties;
  const volumeStyle = {
    '--viewer-volume': `${muted ? 0 : volume}%`,
  } as CSSProperties;
  const { phase, nameEditor } = state;
  const admitted = phase.kind === 'admitted' ? phase : null;
  const media = admitted?.media ?? null;
  const sharing = phase.kind === 'admitted' || phase.kind === 'pending' ? phase.sharing : null;
  const pipStream = sharing === 'live' ? state.stream : null;
  useEffect(() => {
    const video = videoRef.current;
    if (!video || !pipStream) return;
    return () => {
      if (document.pictureInPictureElement === video) {
        void document.exitPictureInPicture().catch(() => undefined);
      }
    };
  }, [pipStream]);
  const joining = phase.kind === 'joining' || (phase.kind === 'idle' && autoJoin);
  const recovering = media === 'recovering';
  const mediaLive = media === 'connected' && admitted?.presenter === 'online';
  const path = state.metrics?.candidatePath;
  const pathLabel = admitted?.presenter === 'offline' ? 'presenter offline'
    : recovering ? 'reconnecting'
    : media !== 'connected' ? 'connecting'
    : path === 'relay' || path === 'direct' ? path : 'connected';
  const peerCount = (state.room?.approvedViewerCount ?? 0) + 1;
  const meta = roomMetaLine(
    roomId.slice(0, 8).toUpperCase(),
    pathLabel,
    peerCount,
    state.room ? formatRemaining(state.room.expiresAt, now) : null,
  );
  const statusLine = `Viewer state: ${describeViewerPhase(phase)}.`;

  const peerRows: PeerDiagnosticsRow[] = [
    {
      id: 'presenter',
      name: 'Presenter',
      metrics: state.metrics,
    },
  ];

  const stage = (
    <div className="viewer-stage" ref={stageRef} onDoubleClick={() => void toggleFullscreen()}>
      <div
        className={`video-viewport video-viewport--${displayMode}`}
        ref={viewportRef}
        tabIndex={0}
        onKeyDown={panWithKeyboard}
        aria-label={displayMode === 'pixel' ? 'Shared screen viewport. Use arrow keys to pan.' : 'Shared screen viewport'}
      >
        <video
          ref={videoRef}
          disablePictureInPicture={!pipStream}
          title="Click for 1:1 · F to fit · Shift-click to point or Shift-drag to draw"
          onPointerMove={event => {
            const video = event.currentTarget;
            if (!event.shiftKey || event.buttons !== 1 || !video.videoWidth || sharing !== 'live') return;
            if (event.timeStamp - lastDraw.current < 80) return;
            const point = framePoint(video, displayMode, event.clientX, event.clientY);
            if (!point) return;
            const { x, y } = point;
            lastDraw.current = event.timeStamp;
            session.point(x, y);
          }}
          onResize={event => setSourceSize({ width: event.currentTarget.videoWidth, height: event.currentTarget.videoHeight })}
          onClick={event => {
            const video = event.currentTarget;
            if (!video.videoWidth || sharing !== 'live' || event.detail > 1) return;
            const point = framePoint(video, displayMode, event.clientX, event.clientY);
            if (!point) return;
            const { x, y } = point;
            viewportRef.current?.focus({ preventScroll: true });
            if (event.shiftKey) session.point(x, y);
            else if (displayMode !== 'pixel') {
              focusPoint.current = { x, y };
              setZoom(1);
              setDisplayMode('pixel');
            } else setDisplayMode('fit');
          }}
          className={`shared-video shared-video--${displayMode}`}
          style={videoStyle}
          autoPlay
          playsInline
          muted={muted}
          onLoadedMetadata={(event) =>
            setSourceSize({ width: event.currentTarget.videoWidth, height: event.currentTarget.videoHeight })
          }
        />
        {state.pointer.kind === 'visible' && sharing === 'live' && (
          <StagePointer videoRef={videoRef} mode={displayMode} pointer={state.pointer} />
        )}
        {sharing === 'paused' ? (
          <SharingPausedSlate />
        ) : sharing === 'idle' && (media === 'connected' || media === 'recovering') ? (
          <div className="negotiating-overlay">Nobody is sharing right now. Chat stays open.</div>
        ) : !state.stream ? (
          <div className="negotiating-overlay">Negotiating secure media…</div>
        ) : null}
      </div>

      {state.metrics && state.stream ? (
        <div className="room-stage-pills">
          {state.metrics.frameWidth && state.metrics.frameHeight ? (
            <span>
              {state.metrics.frameWidth}×{state.metrics.frameHeight}
              {state.metrics.framesPerSecond ? ` · ${state.metrics.framesPerSecond.toFixed(0)} fps` : ''}
              {state.metrics.codec ? ` · ${state.metrics.codec}` : ''}
            </span>
          ) : null}
          {state.metrics.candidatePath === 'direct' || state.metrics.candidatePath === 'relay' ? (
            <span className={`room-stage-pills--path-${state.metrics.candidatePath}`}>
              {state.metrics.candidatePath}
              {state.metrics.roundTripTimeMs ? ` · ${state.metrics.roundTripTimeMs.toFixed(0)} ms` : ''}
            </span>
          ) : null}
        </div>
      ) : null}

      {recovering ? (
        <div className="room-stage-overlay" role="status">
          <strong>Reconnecting…</strong>
          <span>
            The media connection dropped. Recovery is automatic, but you can nudge it if it takes too long.
          </span>
          <Button variant="primary" onClick={() => session.requestReconnect()}>Reconnect now</Button>
        </div>
      ) : null}

      <div className="viewer-controls-zone" onDoubleClick={(event) => event.stopPropagation()}>
        <div className="viewer-toolbar" role="toolbar" aria-label="Viewing controls">
          <div className="viewer-room-status" aria-label={`Room ${roomId.slice(0, 8)}, ${pathLabel}`}>
            <span
              className={mediaLive
                ? 'viewer-room-status__dot viewer-room-status__dot--live'
                : 'viewer-room-status__dot'}
              aria-hidden="true"
            />
            <span className="viewer-room-status__id">{roomId.slice(0, 8).toUpperCase()}</span>
            <span className="viewer-room-status__path" aria-hidden="true">· {pathLabel}</span>
          </div>

          <span className="viewer-toolbar__separator" aria-hidden="true" />

          <div className="display-modes" role="group" aria-label="Display mode">
            {(['fit', 'fill', 'pixel'] as const).map((mode) => (
              <button
                key={mode}
                type="button"
                className={displayMode === mode ? 'toolbar-button toolbar-button--active' : 'toolbar-button'}
                aria-pressed={displayMode === mode}
                onClick={() => setDisplayMode(mode)}
              >
                {mode === 'pixel' ? '1:1' : titleCase(mode)}
              </button>
            ))}
          </div>

          {displayMode === 'pixel' ? (
            <div className="viewer-zoom-control" role="group" aria-label="Pixel zoom">
              <button
                type="button"
                className="viewer-icon-button viewer-zoom-control__button"
                aria-label="Zoom out"
                disabled={zoom <= 0.5}
                onClick={() => setZoom((value) => Math.max(0.5, value - 0.25))}
              >
                <span aria-hidden="true">−</span>
              </button>
              <output aria-live="polite">{Math.round(zoom * 100)}%</output>
              <button
                type="button"
                className="viewer-icon-button viewer-zoom-control__button"
                aria-label="Zoom in"
                disabled={zoom >= 2}
                onClick={() => setZoom((value) => Math.min(2, value + 0.25))}
              >
                <span aria-hidden="true">+</span>
              </button>
            </div>
          ) : null}

          <span className="viewer-toolbar__separator" aria-hidden="true" />

          <div className="viewer-audio-controls">
            <button
              type="button"
              className="viewer-icon-button"
              aria-label={muted ? 'Unmute shared audio' : 'Mute shared audio'}
              onClick={toggleMuted}
            >
              <VolumeIcon muted={muted} />
            </button>
            <input
              className="viewer-volume"
              type="range"
              min="0"
              max="100"
              value={volume}
              style={volumeStyle}
              aria-label="Shared audio volume"
              onChange={changeVolume}
            />
          </div>

          <span className="viewer-toolbar__separator" aria-hidden="true" />

          <button type="button" className="viewer-toolbar__text-button" onClick={openDiagnostics}>
            Diagnostics
          </button>
          <button type="button" className="viewer-toolbar__text-button" onClick={openChat}>
            Chat
          </button>
          {recovering ? (
            <button
              type="button"
              className="viewer-toolbar__text-button"
              onClick={() => session.requestReconnect()}
            >
              Reconnect
            </button>
          ) : null}

          <span className="viewer-toolbar__separator" aria-hidden="true" />

          <div className={nameEditor.kind !== 'closed' ? 'viewer-identity-control viewer-identity-control--open' : 'viewer-identity-control'}>
            {nameEditor.kind !== 'closed' ? (
              <form className="viewer-identity-form" onSubmit={saveDisplayName}>
                <input
                  autoFocus
                  aria-label="Name shown to presenter"
                  aria-invalid={nameEditor.kind === 'editing' && nameEditor.error !== undefined}
                  value={nameEditor.draft}
                  readOnly={nameEditor.kind === 'saving'}
                  maxLength={48}
                  autoComplete="name"
                  placeholder="Your name"
                  onChange={(event) => session.changeNameDraft(event.target.value)}
                />
                <button
                  type="submit"
                  className="viewer-toolbar__text-button viewer-identity-form__save"
                  disabled={nameEditor.kind === 'saving' || draftDisplayName(nameEditor.draft) === state.displayName}
                >
                  {nameEditor.kind === 'saving' ? 'Saving…' : 'Save'}
                </button>
                <button
                  type="button"
                  className="viewer-icon-button viewer-identity-form__cancel"
                  aria-label="Cancel name edit"
                  onClick={() => session.cancelNameEdit()}
                >
                  <span aria-hidden="true">×</span>
                </button>
                {nameEditor.kind === 'editing' && nameEditor.error ? (
                  <span className="viewer-identity-error" role="alert">{nameEditor.error}</span>
                ) : null}
              </form>
            ) : (
              <button
                type="button"
                className="viewer-toolbar__text-button viewer-identity-trigger"
                aria-label={state.displayName ? 'Edit viewer name' : 'Set viewer name'}
                onClick={() => session.openNameEditor()}
              >
                <span>{state.displayName || 'Set name'}</span>
              </button>
            )}
          </div>

          <span className="viewer-toolbar__spacer" />

          {pipStream && document.pictureInPictureEnabled && (
            <button
              type="button"
              className="viewer-icon-button"
              aria-label="Toggle picture-in-picture"
              title="Picture-in-picture"
              onClick={() => {
                const video = videoRef.current;
                if (!video || !video.videoWidth) return;
                if (document.pictureInPictureElement === video) {
                  void document.exitPictureInPicture().catch(() => undefined);
                  return;
                }
                void video.requestPictureInPicture().then(() => {
                  if (video.srcObject !== pipStream || video.disablePictureInPicture || !video.isConnected) {
                    if (document.pictureInPictureElement === video) return document.exitPictureInPicture();
                  }
                }).catch(() => undefined);
              }}
            >
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                <rect x="2" y="4" width="20" height="16" rx="2" stroke="currentColor" strokeWidth="1.6" />
                <rect x="11" y="11" width="8" height="6" rx="1" fill="currentColor" />
              </svg>
            </button>
          )}
          <button
            type="button"
            className="viewer-icon-button"
            aria-label={isFullscreen ? 'Exit fullscreen' : 'Enter fullscreen'}
            onClick={() => void toggleFullscreen()}
          >
            <FullscreenIcon active={isFullscreen} />
          </button>

          <span className="viewer-toolbar__separator" aria-hidden="true" />

          <button type="button" className="viewer-toolbar__text-button viewer-toolbar__leave" onClick={leaveSession}>
            Leave
          </button>
        </div>
      </div>

      {admitted?.reconnecting ? (
        <p className="signaling-banner signaling-banner--overlay" role="status">
          Reconnecting to the room. Healthy media remains open.
        </p>
      ) : admitted?.presenter === 'offline' ? (
        <p className="signaling-banner signaling-banner--overlay" role="status">
          Presenter signaling is reconnecting. Healthy media remains open.
        </p>
      ) : null}
    </div>
  );

  if (admitted) {
    return (
      <div className="app-shell viewer-shell viewer-shell--immersive room-shell">
        <RoomHeader
          live={mediaLive && sharing === 'live'}
          paused={sharing === 'paused'}
          title="Shared room"
          meta={meta}
        >
          <Button variant="quiet" onClick={openChat}>Chat</Button>
          <button
            type="button"
            className={theatre ? 'room-theatre-toggle room-theatre-toggle--active' : 'room-theatre-toggle'}
            aria-pressed={theatre}
            onClick={toggleTheatre}
          >
            Theatre <kbd>T</kbd>
          </button>
          <Button variant="quiet" onClick={leaveSession}>Leave</Button>
        </RoomHeader>

        <div className={theatre ? 'room-layout room-layout--theatre' : 'room-layout'}>
          <div className="room-stage-column">{stage}</div>
          {!theatre ? (
            <RoomPanel
              tabs={[
                { id: 'chat', label: 'Chat' },
                { id: 'diagnostics', label: 'Diagnostics' },
              ]}
              active={panelTab}
              onSelect={(id) => setPanelTab(id as PanelTab)}
              meta={`${peerCount} here`}
            >
              {panelTab === 'chat' ? (
                <ChatPanel log={session.chat} onSend={(text) => session.sendChat(text)} />
              ) : (
                <DiagnosticsPanel
                  incomingBitrate={state.metrics?.bitrate ?? null}
                  requestVideoLimit={mediaLive ? (reduced) => session.requestVideoLimit(reduced) : undefined}
                  outgoingBitrate={null}
                  history={bitrateHistory}
                  peers={peerRows}
                  roomId={roomId}
                  report={() => session.diagnosticsJson()}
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

        <div className="sr-only" aria-live="polite">{statusLine}</div>
      </div>
    );
  }

  return (
    <div className="app-shell viewer-shell">
      <AppHeader />
      <main className="viewer-main">
        {phase.kind === 'idle' && !autoJoin ? (
          <section className="access-request" aria-labelledby="access-title">
            <p className="eyebrow">Secure room</p>
            <h1 id="access-title">Join the share.</h1>
            <p>Choose a label so the presenter can recognize this browser. Some rooms require approval.</p>
            <form onSubmit={requestAccess}>
              <label className="field">
                <span>Display name <small>optional</small></span>
                <input
                  value={joinName}
                  maxLength={48}
                  autoComplete="name"
                  onChange={(event) => setJoinName(event.target.value)}
                  placeholder="How should the presenter recognize you?"
                />
              </label>
              <Button variant="primary" type="submit">Join room</Button>
            </form>
            <div className="privacy-note">
              <strong>Before you continue</strong>
              <span>A direct WebRTC connection may reveal network endpoints to the presenter.</span>
            </div>
          </section>
        ) : null}

        {joining || phase.kind === 'pending' ? (
          <div className="waiting-state" role="status">
            <div className="waiting-state__signal" aria-hidden="true"><span /><span /><span /></div>
            <h1>{joining ? 'Joining the room' : 'Waiting for the presenter'}</h1>
            <p>
              {phase.kind === 'joining' && phase.retrying
                ? 'Cannot reach the room server yet. Retrying automatically.'
                : joining
                  ? 'Authenticating this secure invitation.'
                  : 'No SDP or media is exchanged until the presenter approves you.'}
            </p>
          </div>
        ) : null}

        {phase.kind === 'pending' && phase.reconnecting ? (
          <p className="signaling-banner" role="status">Reconnecting to the room…</p>
        ) : null}

        {phase.kind === 'ended' ? <TerminalState reason={phase.reason} error={phase.error} /> : null}
      </main>
      <div className="sr-only" aria-live="polite">{statusLine}</div>
    </div>
  );
}

function TerminalState({ reason, error }: { reason: ViewerEndReason; error: string | undefined }) {
  const content: Record<ViewerEndReason, [string, string]> = {
    rejected: ['Access was not approved', 'The presenter rejected this request.'],
    'request-expired': ['Your request to join expired', 'The presenter did not respond in time. You can ask again.'],
    kicked: ['You were removed', 'The presenter ended this viewer connection.'],
    'room-ended': ['The share has ended', 'The presenter closed the room.'],
    'room-expired': ['This room expired', 'Ask the presenter for a new secure invitation.'],
    failed: ['The connection could not continue', error ?? 'Check the invitation and try again.'],
  };
  const [title, message] = content[reason];
  return (
    <section className="centered-state">
      <p className="eyebrow">Viewer session</p>
      <h1>{title}</h1>
      <p>{message}</p>
      <div className="centered-state__actions">
        {reason === 'request-expired' ? (
          // The invitation secret survives a reload in this tab, so reloading
          // asks again with a fresh request.
          <Button variant="primary" onClick={() => window.location.reload()}>Ask again</Button>
        ) : null}
        <a className="button button--secondary" href="/">Return home</a>
      </div>
    </section>
  );
}

function SharingPausedSlate() {
  return (
    <div className="viewer-sharing-paused" role="status" aria-live="polite">
      <span className="viewer-sharing-paused__icon" aria-hidden="true">
        <i />
        <i />
      </span>
      <strong>Sharing paused</strong>
      <span>The presenter will resume with a new source.</span>
    </div>
  );
}

function titleCase(value: string): string {
  return value.charAt(0).toUpperCase() + value.slice(1);
}

function VolumeIcon({ muted }: { muted: boolean }) {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M3 9v6h5l5 5V4L8 9H3Z" fill="currentColor" />
      {muted ? (
        <path d="m16.5 8 4 8M20.5 8l-4 8" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
      ) : (
        <path d="M16.2 8.4a5 5 0 0 1 0 7.2M18.8 6a8.3 8.3 0 0 1 0 12" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
      )}
    </svg>
  );
}

function FullscreenIcon({ active }: { active: boolean }) {
  return active ? (
    <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  ) : (
    <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M9 4H4v5M15 4h5v5M9 20H4v-5M15 20h5v-5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}
