import { Button } from '@/components/ui/button';
import type { RoomSnapshot } from '@/generated/protocol';
import type { CodecMode } from '@/lib/webrtc/codec-capability-service';
import type { CaptureMode, EncodingProfile, QualityStrategy } from '@/lib/webrtc/profiles';
import { formatResolution } from '@/utils/format';
import type { PresenterSessionState } from '../session/presenter-session';
import type { Capture, SharingSync } from '../session/capture-machine';
import type { PresenterConnection } from '../session/connection-machine';
import type { PresenterNotice } from '../session/notice-machine';
import {
  captureDimensions,
  type CaptureResolution,
} from '@/lib/media/capture-resolution';
import { LocalStreamPreview } from './local-stream-preview';

interface PresenterStageProps {
  state: PresenterSessionState;
  requestedProfile: EncodingProfile;
  codecModes: readonly CodecMode[];
  onSetPreferences: (preferences: {
    captureMode?: CaptureMode;
    captureResolution?: CaptureResolution;
    qualityStrategy?: QualityStrategy;
    codecMode?: CodecMode;
    audioRequested?: boolean;
  }) => void;
  onChangeSource: () => void;
  onDismissNotice: () => void;
}

export function PresenterStage({
  state,
  requestedProfile,
  codecModes,
  onSetPreferences,
  onChangeSource,
  onDismissNotice,
}: PresenterStageProps) {
  const { capture } = state;
  const ended = capture.kind === 'ended';
  const modeDescription = state.captureMode === 'text' ? 'Text & documents' : 'Motion & video';
  const captureTarget = captureDimensions(state.captureResolution);
  const resolution = capture.kind === 'live'
    ? formatResolution(capture.settings.width, capture.settings.height)
    : `${formatResolution(captureTarget.width, captureTarget.height)} target`;
  const frameRate = capture.kind === 'live'
    ? capture.settings.frameRate?.toFixed(0) ?? 'Unknown'
    : String(requestedProfile.maxFramerate);
  const dotModifier = capture.kind === 'live'
    ? ' presenter-stage__status-dot--live'
    : capture.kind === 'paused'
      ? ' presenter-stage__status-dot--paused'
      : '';
  const connectionLine = connectionNotice(state.connection, capture, state.sharing);
  const notice = state.notices.notice;

  return (
    <section className="presenter-stage" aria-labelledby="presenter-stage-status">
      <header className="presenter-stage__header">
        <div className="presenter-stage__status heading-status">
          <i className={`presenter-stage__status-dot${dotModifier}`} aria-hidden="true" />
          <strong id="presenter-stage-status">{statusLabel(capture, state.connection)}</strong>
          <span aria-hidden="true">·</span>
          <span>{modeDescription} · {resolution} · {frameRate} FPS</span>
        </div>
      </header>

      <LocalStreamPreview
        capture={capture}
        pointer={state.pointer}
        adaptiveMotion={state.captureMode === 'motion' && state.qualityStrategy === 'adaptive'}
      />
      {state.receipt.kind === 'received' && capture.kind === 'live' && (
        <div className="presenter-stage__receipt" role="status">{state.receipt.name} received your video</div>
      )}

      <div className="presenter-stage__toolbar" aria-label="Sharing controls">
        <fieldset className="presenter-stage__mode" disabled={ended}>
          <legend className="sr-only">Capture mode</legend>
          <button
            type="button"
            className={state.captureMode === 'text' ? 'is-active' : ''}
            aria-pressed={state.captureMode === 'text'}
            onClick={() => onSetPreferences({ captureMode: 'text' })}
          >
            Text
          </button>
          <button
            type="button"
            className={state.captureMode === 'motion' ? 'is-active' : ''}
            aria-pressed={state.captureMode === 'motion'}
            onClick={() => onSetPreferences({ captureMode: 'motion' })}
          >
            Motion
          </button>
        </fieldset>

        <label className="presenter-stage__audio">
          <input
            type="checkbox"
            checked={state.audioRequested}
            onChange={(event) => onSetPreferences({ audioRequested: event.target.checked })}
            disabled={capture.kind !== 'idle' && capture.kind !== 'paused'}
          />
          <span>Share audio</span>
        </label>

        <label className="presenter-stage__select">
          <span className="sr-only">Capture resolution</span>
          <select
            aria-label="Capture resolution"
            value={state.captureResolution}
            onChange={(event) => onSetPreferences({
              captureResolution: event.target.value as CaptureResolution,
            })}
            disabled={ended}
          >
            <option value="1440p">1440p capture</option>
            <option value="4k">4K capture</option>
          </select>
        </label>

        <label className="presenter-stage__select">
          <span className="sr-only">Codec</span>
          <select
            aria-label="Codec"
            value={state.codecMode}
            onChange={(event) => onSetPreferences({ codecMode: event.target.value as CodecMode })}
            disabled={ended}
          >
            {codecModes.map((mode) => (
              <option key={mode} value={mode}>{mode === 'auto' ? 'Auto codec' : mode}</option>
            ))}
          </select>
        </label>

        <label className="presenter-stage__select presenter-stage__select--quality">
          <span className="sr-only">Quality control</span>
          <select
            aria-label="Quality control"
            value={state.qualityStrategy}
            onChange={(event) => onSetPreferences({ qualityStrategy: event.target.value as QualityStrategy })}
            disabled={ended}
          >
            <option value="adaptive">Adaptive quality</option>
            <option value="fixed">Locked to high</option>
          </select>
        </label>

        {capture.kind === 'live' ? (
          <Button
            className="presenter-stage__change-source"
            variant="primary"
            onClick={onChangeSource}
            disabled={capture.sourceChange !== null}
          >
            Change source
          </Button>
        ) : null}
      </div>

      <div className="presenter-stage__footer">
        <span>{resolution}</span>
        <span aria-hidden="true">·</span>
        <span>{frameRate} FPS</span>
        <span aria-hidden="true">·</span>
        <span>{(requestedProfile.maxBitrate / 1_000_000).toFixed(1)} Mbps ceiling</span>
      </div>

      <div className="presenter-stage__notices" aria-live="polite">
        {connectionLine ? <p className="inline-notice inline-notice--warning">{connectionLine}</p> : null}
        {state.connection.kind === 'rejected' ? (
          <p className="inline-notice inline-notice--danger">
            Couldn&apos;t join the room: {state.connection.message}
          </p>
        ) : null}
        {state.warning ? <p className="inline-notice inline-notice--warning">{state.warning}</p> : null}
        {notice ? (
          <p className="inline-notice inline-notice--danger presenter-stage__notice">
            <span>{noticeCopy(notice, state.snapshot)}</span>
            <button type="button" className="presenter-stage__notice-dismiss" onClick={onDismissNotice}>
              Dismiss
            </button>
          </p>
        ) : null}
      </div>
    </section>
  );
}

function statusLabel(capture: Capture, connection: PresenterConnection): string {
  switch (capture.kind) {
    case 'ended':
      return 'Room ended';
    case 'live':
      return "You're sharing your screen";
    case 'acquiring':
      return capture.from === 'paused' ? 'Resuming sharing' : 'Starting to share';
    case 'suspending':
      return capture.target === 'paused' ? 'Pausing sharing' : 'Stopping sharing';
    case 'paused':
      return 'Sharing paused';
    case 'idle':
      switch (connection.kind) {
        case 'connected':
          return 'Ready to share';
        case 'connecting':
          return 'Connecting to room';
        case 'reconnecting':
          return 'Reconnecting to room';
        case 'rejected':
          return 'Room unavailable';
      }
  }
}

/** Signaling loss while the status line is about the capture, not the room. */
function connectionNotice(
  connection: PresenterConnection,
  capture: Capture,
  sharing: SharingSync,
): string | null {
  if (connection.kind !== 'reconnecting') return null;
  if (capture.kind === 'live') {
    return 'Reconnecting to the room. Connected viewers keep receiving your screen.';
  }
  if (sharing.desired !== null) {
    return 'Reconnecting to the room. Viewers are updated once it reconnects.';
  }
  return capture.kind === 'idle' ? null : 'Reconnecting to the room.';
}

function noticeCopy(notice: PresenterNotice, snapshot: RoomSnapshot | null): string {
  if (notice.kind === 'capture-error') return notice.message;
  const viewer = [...(snapshot?.pendingViewers ?? []), ...(snapshot?.approvedViewers ?? [])]
    .find((candidate) => candidate.peerId === notice.action.peerId);
  const who = viewer?.displayName || 'this viewer';
  const verb = notice.action.kind === 'approve'
    ? 'approve'
    : notice.action.kind === 'reject'
      ? 'deny'
      : 'remove';
  switch (notice.reason) {
    case 'not-connected':
      return `Couldn't ${verb} ${who} while the room is reconnecting. Try again once it's back.`;
    case 'room_full':
      return `Couldn't approve ${who}. The room is full; raise the viewer limit first.`;
    case 'rate_limited':
      return `Couldn't ${verb} ${who}. Too many requests; wait a moment and try again.`;
    default:
      return `Couldn't ${verb} ${who}. Try again.`;
  }
}
