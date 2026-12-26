import type { CandidatePath } from '@/lib/webrtc/candidate-pair-classifier';
import type { WebRtcMetrics } from '@/lib/webrtc/stats-collector';
import { formatBitrate, formatPercent, formatResolution } from '@/utils/format';

/** A name and what was measured, or `null` while nothing is known. */
export type StatRow = readonly [name: string, value: string | null];

const PATHS: Record<CandidatePath, string | null> = {
  direct: 'Direct', relay: 'Through the server', determining: 'Finding a way…', unavailable: null,
};

/** One connection as rows for the Stats tab. */
export function metricRows(metrics: WebRtcMetrics | null | undefined): StatRow[] {
  const { bitrate, frameWidth, frameHeight, framesPerSecond, roundTripTimeMs, packetLossRatio, codec } = metrics ?? {};
  return [
    ['Connection', PATHS[metrics?.candidatePath ?? 'unavailable']],
    ['Bitrate', bitrate === undefined ? null : formatBitrate(bitrate)],
    ['Picture', frameWidth && frameHeight ? formatResolution(frameWidth, frameHeight) : null],
    ['Frame rate', framesPerSecond ? `${framesPerSecond.toFixed(0)} fps` : null],
    ['Round trip', milliseconds(roundTripTimeMs)],
    ['Packet loss', packetLossRatio === undefined ? null : formatPercent(packetLossRatio)],
    ['Video codec', codec?.replace(/^video\//iu, '') ?? null],
    ...soundRows(metrics?.audio),
  ];
}

/** Only what this browser counts. There are none without shared sound. */
function soundRows(audio: WebRtcMetrics['audio']): StatRow[] {
  if (!audio) return [];
  const rows: StatRow[] = [
    ['Sound packets lost', audio.packetsLost === undefined ? null : String(audio.packetsLost)],
    ['Sound jitter', milliseconds(audio.jitterMs, 1)],
  ];
  if (audio.concealedSamples !== undefined) rows.push(['Sound filled in', `${audio.concealedSamples} samples`]);
  if (audio.concealmentEvents !== undefined) rows.push(['Times filled in', String(audio.concealmentEvents)]);
  if (audio.interruptions !== undefined) {
    const length = milliseconds(audio.interruptionMs);
    rows.push(['Sound gaps', length ? `${audio.interruptions}, ${length}` : String(audio.interruptions)]);
  }
  return rows;
}

function milliseconds(value: number | undefined, digits = 0): string | null {
  return value === undefined ? null : `${value.toFixed(digits)} ms`;
}
