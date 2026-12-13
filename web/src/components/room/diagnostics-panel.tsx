import {
  bitrateChartCeiling,
  bitratePeak,
  type BitrateSample,
} from '@/lib/metrics/bitrate-history';
import { audioIssue, type WebRtcMetrics } from '@/lib/webrtc/stats-collector';
import { formatBitrate, formatPercent } from '@/utils/format';

export const DIAGNOSTICS_HISTORY_WINDOW_MS = 60_000;

export interface PeerDiagnosticsRow {
  id: string;
  name: string;
  metrics: WebRtcMetrics | undefined | null;
  note?: string | null;
}

interface DiagnosticsPanelProps {
  incomingBitrate: number | null;
  outgoingBitrate: number | null;
  history: readonly BitrateSample[];
  peers: readonly PeerDiagnosticsRow[];
  roomId: string;
  report: () => string;
  requestVideoLimit?: (reduced: boolean) => void;
}

export function DiagnosticsPanel({
  incomingBitrate,
  outgoingBitrate,
  history,
  peers,
  roomId,
  report,
  requestVideoLimit,
}: DiagnosticsPanelProps) {
  const onExport = () => {
    const blob = new Blob([report()], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = `clarity-diagnostics-${roomId}.json`;
    anchor.click();
    URL.revokeObjectURL(url);
  };

  return (
    <div className="room-diag">
      <div className="room-diag__tiles">
        <div className="room-diag__tile">
          <span>Incoming</span>
          <strong>{formatBitrate(incomingBitrate ?? undefined)}</strong>
        </div>
        <div className="room-diag__tile">
          <span>Outgoing</span>
          <strong>{formatBitrate(outgoingBitrate ?? undefined)}</strong>
        </div>
      </div>

      <BitrateSparkline samples={history} />
      {requestVideoLimit && (
        <div>
          <div className="room-diag__heading">Request video quality</div>
          <button type="button" className="room-diag__export" onClick={() => requestVideoLimit(true)}>Data saver</button>
          <button type="button" className="room-diag__export" onClick={() => requestVideoLimit(false)}>Normal</button>
        </div>
      )}

      <div className="room-diag__heading">Per peer</div>
      {peers.length > 0 ? (
        <div className="room-diag__peers">
          {peers.map((peer) => {
            const issue = audioIssue(peer.metrics?.audioHistory ?? []);
            const {
              candidatePath: path = 'unknown',
              roundTripTimeMs: rttMs,
              packetLossRatio: lossRatio,
              audio,
              codec,
            } = peer.metrics ?? {};
            return (
              <div className="room-diag__peer" key={peer.id}>
                <div className="room-diag__peer-head">
                  <strong>{peer.name}</strong>
                  <span className={`room-diag__badge room-diag__badge--${path}`}>
                    {path === 'direct' || path === 'relay' ? path : 'p2p?'}
                  </span>
                </div>
                <div className="room-diag__stats">
                  <span><span>rtt</span><span>{rttMs === undefined ? '—' : `${rttMs.toFixed(0)} ms`}</span></span>
                  <span><span>loss</span><span>{lossRatio === undefined ? '—' : formatPercent(lossRatio)}</span></span>
                  <span><span>codec</span><span>{codec ?? '—'}</span></span>
                </div>
                {issue && <div className="room-diag__note">{issue}</div>}
                {audio && (
                  <div className="room-diag__note">
                    Audio · {audio.packetsLost ?? '—'} packets lost · {audio.jitterMs?.toFixed(1) ?? '—'} ms jitter
                    {audio.concealedSamples !== undefined && <> · {audio.concealedSamples} concealed samples</>}
                    {audio.concealmentEvents !== undefined && <> · {audio.concealmentEvents} concealment events</>}
                    {audio.interruptions !== undefined && <> · {audio.interruptions} interruptions</>}
                    {audio.interruptionMs !== undefined && <> ({audio.interruptionMs.toFixed(0)} ms)</>}
                  </div>
                )}
                {peer.note ? <div className="room-diag__note">{peer.note}</div> : null}
              </div>
            );
          })}
        </div>
      ) : (
        <p className="room-diag__empty">Peer connections appear here once media flows.</p>
      )}

      <button type="button" className="room-diag__export" onClick={onExport}>
        Export redacted report
      </button>
    </div>
  );
}

const SPARK_WIDTH = 280;
const SPARK_HEIGHT = 80;
const SPARK_TOP = 14;

function BitrateSparkline({ samples }: { samples: readonly BitrateSample[] }) {
  const latest = samples.at(-1)?.sampledAt ?? Date.now();
  const peak = bitratePeak(samples);
  const ceiling = bitrateChartCeiling(peak);
  const points = samples.map((sample) => {
    const age = latest - sample.sampledAt;
    const x = Math.max(
      0,
      Math.min(SPARK_WIDTH, SPARK_WIDTH * (1 - age / DIAGNOSTICS_HISTORY_WINDOW_MS)),
    );
    const y = SPARK_HEIGHT - (sample.bitrate / ceiling) * (SPARK_HEIGHT - SPARK_TOP);
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });
  const first = points[0] ?? `0,${SPARK_HEIGHT}`;
  const last = points.at(-1) ?? first;
  const area = [
    `${first.split(',')[0]},${SPARK_HEIGHT}`,
    ...points,
    `${last.split(',')[0]},${SPARK_HEIGHT}`,
  ].join(' ');

  return (
    <div className="room-diag__spark">
      <svg
        viewBox={`0 0 ${SPARK_WIDTH} ${SPARK_HEIGHT}`}
        preserveAspectRatio="none"
        role="img"
        aria-label={`Bitrate over the last 60 seconds, peaking at ${formatBitrate(peak)}.`}
      >
        <polygon className="room-diag__spark-area" points={area} />
        <polyline className="room-diag__spark-line" points={points.join(' ')} fill="none" />
      </svg>
      <span aria-hidden="true">bitrate · 60s</span>
    </div>
  );
}
