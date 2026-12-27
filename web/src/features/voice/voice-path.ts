import { classifyCandidatePair, type BrowserRtcReport } from '@/lib/webrtc/candidate-pair-classifier';

export type VoicePath = 'direct' | 'relay' | 'mixed' | 'unknown' | 'interrupted';

// Report only selected paths carrying media. Never store addresses, candidate
// IDs or the underlying RTC stats in a view, telemetry event or log.
export function voicePath(reports: RTCStatsReport[], states: RTCPeerConnectionState[] = []): VoicePath {
  // A selected pair can remain in the report after UDP stops working.
  if (states.some(state => state === 'disconnected' || state === 'failed')) return 'interrupted';
  const paths = new Set<VoicePath>();
  for (const report of reports) {
    const entries: BrowserRtcReport[] = [];
    report.forEach((entry: BrowserRtcReport) => entries.push(entry));
    const selected = entries.find(row => row.type === 'transport')?.selectedCandidatePairId;
    if (!selected) continue;
    if (!entries.some(row => row.id === selected && row.type === 'candidate-pair' && row.state === 'succeeded')) {
      return 'unknown';
    }
    const { path, localType, remoteType } = classifyCandidatePair(entries);
    if (path === 'relay') paths.add('relay');
    else if (path === 'direct' && localType && remoteType) paths.add('direct');
    else return 'unknown';
  }
  if (paths.size === 2) return 'mixed';
  return paths.has('relay') ? 'relay' : paths.has('direct') ? 'direct' : 'unknown';
}
