import {
  BITRATE_HISTORY_WINDOW_MS,
  bitrateChartCeiling,
  bitratePeak,
  type BitrateSample,
} from '@/lib/metrics/bitrate-history';
import { formatBitrate } from '@/utils/format';

const WIDTH = 320;
const HEIGHT = 72;

interface BitrateGraphProps {
  /** What is measured: what this computer sends, or what it gets. */
  direction: 'Upload' | 'Download';
  /** `undefined` while it is not measured. */
  current: number | undefined;
  samples: readonly BitrateSample[];
}

/** The bitrate now, and how it went over the last half minute. */
export function BitrateGraph({ direction, current, samples }: BitrateGraphProps) {
  const latest = samples.at(-1)?.sampledAt ?? Date.now();
  const peak = Math.max(current ?? 0, bitratePeak(samples));
  const ceiling = bitrateChartCeiling(peak);
  const points = samples.map(({ sampledAt, bitrate }) => {
    const age = Math.min(1, (latest - sampledAt) / BITRATE_HISTORY_WINDOW_MS);
    return [WIDTH * (1 - age), HEIGHT * (1 - bitrate / ceiling)] as const;
  });
  const line = points.map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(' ');
  const start = points[0]?.[0] ?? WIDTH;
  const measured = current !== undefined || samples.length > 0;
  const description = `${direction} bitrate over the last 30 seconds. ` + (measured
    ? `Current ${current === undefined ? 'unknown' : formatBitrate(current)}; peak ${formatBitrate(peak)}.`
    : 'Nothing is measured yet.');

  return (
    <figure className="bitrate-graph">
      <p className="bitrate-graph__now">
        <span>{direction}</span>
        <strong>{current === undefined ? '—' : formatBitrate(current)}</strong>
      </p>
      <svg viewBox={`0 0 ${WIDTH} ${HEIGHT}`} preserveAspectRatio="none" role="img" aria-label={description}>
        <polygon points={`${start.toFixed(1)},${HEIGHT} ${line} ${WIDTH},${HEIGHT}`} />
        <polyline points={line} />
      </svg>
      <figcaption>
        <span>30s ago</span>
        {measured && <span>Peak {formatBitrate(peak)}</span>}
        <span>Now</span>
      </figcaption>
    </figure>
  );
}
