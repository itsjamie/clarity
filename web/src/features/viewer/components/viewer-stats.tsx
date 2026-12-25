import { BitrateGraph } from '@/components/room/bitrate-graph';
import { metricRows } from '@/components/room/metric-rows';
import { ExportReport, StatRows } from '@/components/room/room-stats';
import { SaveBandwidth } from '@/components/room/save-bandwidth';
import { Banner } from '@/components/ui/banner';
import type { BitrateSample } from '@/lib/metrics/bitrate-history';
import { audioIssue } from '@/lib/webrtc/stats-collector';

import type { ViewerSession, ViewerSessionState } from '../session/viewer-session';

/** Everything technical about what this viewer gets. */
export function ViewerStats({ session, state, samples }: {
  session: ViewerSession;
  state: ViewerSessionState;
  samples: readonly BitrateSample[];
}) {
  const { metrics, dataSaver } = state;
  const issue = audioIssue(metrics?.audioHistory ?? []);
  return (
    <div className="room-stats">
      <BitrateGraph direction="Download" current={metrics?.bitrate} samples={samples} />
      <SaveBandwidth on={dataSaver} onChange={(on) => session.setDataSaver(on)} />
      {issue && <Banner tone="warning">{issue}</Banner>}
      <StatRows rows={metricRows(metrics)} />
      <ExportReport report={() => session.diagnosticsJson()} />
    </div>
  );
}
