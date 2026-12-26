import { useState } from 'react';

import { BitrateGraph } from '@/components/room/bitrate-graph';
import { metricRows, type StatRow } from '@/components/room/metric-rows';
import { ExportReport, StatRows } from '@/components/room/room-stats';
import { Button } from '@/components/ui/button';
import { Field, Select } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import type { PeerSnapshot } from '@/generated/protocol';
import { useNow } from '@/hooks/use-now';
import type { BitrateSample } from '@/lib/metrics/bitrate-history';
import type { CodecMode } from '@/lib/webrtc/codec-capability-service';
import { profilesForMode, type CaptureMode } from '@/lib/webrtc/profiles';
import { formatResolution } from '@/utils/format';

import type { PresenterSession, PresenterSessionState } from '../session/presenter-session';
import { isRecovering, type PeerRecovery } from '../webrtc/peer-recovery-machine';
import type { PresenterPeerStatus } from '../webrtc/presenter-connection-manager';
import { viewerConnection } from './viewer-connection';
import { viewerName } from './viewer-name';

interface PresenterStatsProps {
  session: PresenterSession;
  state: PresenterSessionState;
  codecModes: readonly CodecMode[];
  /** Sent to everyone together. `undefined` while it is not measured. */
  bitrate: number | undefined;
  samples: readonly BitrateSample[];
}

/** Everything technical about what goes out. */
export function PresenterStats({ session, state, codecModes, bitrate, samples }: PresenterStatsProps) {
  const viewers = state.snapshot?.approvedViewers ?? [];
  const connected = state.connection.kind === 'connected';
  // A change of "Best for" is only for whoever joins next, until the source changes.
  const inUse = Object.values(state.peerStatuses).map(({ profile }) => profile.mode);
  return (
    <div className="room-stats">
      {state.capture.kind === 'live' && (
        <OwnScreen stream={state.capture.stream} modes={inUse.length > 0 ? inUse : [state.captureMode]} />
      )}
      <BitrateGraph direction="Upload" current={bitrate} samples={samples} />
      {viewers.length === 0 ? <p className="stat-note">There is more here once someone watches.</p> : (
        <div>
          {viewers.map((viewer) => (
            <ViewerStats
              key={viewer.peerId}
              viewer={viewer}
              status={state.peerStatuses[viewer.peerId]}
              alone={viewers.length === 1}
              connected={connected}
              onRestart={() => void session.restartViewerIce(viewer.peerId)}
            />
          ))}
        </div>
      )}
      <Field label="Preferred codec">
        {(control) => (
          <Select
            {...control}
            size="md"
            value={state.codecMode}
            onChange={(event) => void session.setPreferences({ codecMode: event.currentTarget.value as CodecMode })}
          >
            {codecModes.map((mode) => <option key={mode} value={mode}>{mode === 'auto' ? 'Automatic' : mode}</option>)}
          </Select>
        )}
      </Field>
      <ExportReport report={() => session.diagnosticsJson()} />
    </div>
  );
}

/** What the browser captures now, and the most that one viewer is sent of it. */
function OwnScreen({ stream, modes }: { stream: MediaStream; modes: readonly CaptureMode[] }) {
  // The browser doesn't tell when a shared window changes its size, so this looks once a second.
  useNow();
  const { width, height, frameRate } = stream.getVideoTracks()[0]?.getSettings() ?? {};
  const most = Math.max(...modes.map((mode) => profilesForMode(mode)[0]?.maxBitrate ?? 0));
  const facts = [
    width && height ? formatResolution(width, height) : null,
    frameRate ? `${frameRate.toFixed(0)} pictures a second` : null,
    `at most ${most / 1_000_000} Mbit/s`,
  ];
  return <p className="stat-note">Your screen: {facts.filter(Boolean).join(', ')}</p>;
}

interface ViewerStatsProps {
  viewer: PeerSnapshot;
  status: PresenterPeerStatus | undefined;
  /** Nobody else is watching, so there is no choice to make first. */
  alone: boolean;
  connected: boolean;
  onRestart: () => void;
}

function ViewerStats({ viewer, status, alone, connected, onRestart }: ViewerStatsProps) {
  const [open, setOpen] = useState(alone);
  const { words, tone } = viewerConnection(status);
  const note = status && (recoveryText(status.recovery) ?? status.qualityNote);
  return (
    <details className="stat-peer" open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary>
        <strong>{viewerName(viewer)}</strong>
        <span className="viewer-connection" data-tone={tone}>{words}</span>
        <Icon name="chevron-down" size={16} />
      </summary>
      <StatRows rows={peerRows(status)} />
      {note && <p className="stat-note">{note}</p>}
      <Button size="sm" disabled={!status || !connected || isRecovering(status.recovery)} onClick={onRestart}>
        Restart connection
      </Button>
    </details>
  );
}

function peerRows(status: PresenterPeerStatus | undefined): StatRow[] {
  return [
    ...metricRows(status?.metrics),
    ['Quality level', status?.profile.label ?? null],
    ['Restarts', String(status?.iceRestartCount ?? 0)],
  ];
}

function recoveryText(recovery: PeerRecovery): string | null {
  switch (recovery.kind) {
    case 'healthy':
      return null;
    case 'restarting':
      return `Restarting the connection, try ${recovery.attempt}.`;
    case 'stalled':
      return 'The restart goes on once the server is back.';
    case 'rebuilding':
      return 'Building a new connection.';
  }
}
