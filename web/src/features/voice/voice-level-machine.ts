/** An audio receiver can report levels for recently played packets, including
 * packets from a previous playback period. A new period starts quiet. A voiced
 * packet starts or extends speech for 200 ms. A gap expires it. If the receiver
 * omits levels, use its speaker signal while the sink plays. Reset on mute,
 * pause or re-routing. Detaching destroys this machine with its sink. */
export type Level =
  | { kind: 'quiet'; since: number }
  | { kind: 'speaking'; last: number }
  | { kind: 'fallback'; since: number };

type Source = Pick<RTCRtpSynchronizationSource, 'timestamp' | 'audioLevel'>;
type Sample = { kind: 'reset'; now: number }
  | { kind: 'sample'; now: number; sources: readonly Source[] };

/** Chromium can return an epoch-based packet time whereas other receivers
 * use the document's time origin. Compare both against performance.now(). */
export function playoutTime(timestamp: number, timeOrigin: number) {
  return timestamp >= timeOrigin ? timestamp - timeOrigin : timestamp;
}

export function measure(level: Level, event: Sample): Level {
  const { now } = event;
  if (event.kind === 'reset') return { kind: 'quiet', since: now };
  const since = level.kind === 'speaking' ? level.last : level.since;
  // A receiver can list an old source alongside its replacement.
  let latest: Source | undefined;
  for (const source of event.sources) {
    if (source.timestamp >= since && source.timestamp <= now && (!latest || source.timestamp > latest.timestamp)) {
      latest = source;
    }
  }
  if (latest && now - latest.timestamp < 200) {
    if (latest.audioLevel === undefined) return { kind: 'fallback', since: latest.timestamp };
    if (latest.audioLevel >= 0.012) return { kind: 'speaking', last: latest.timestamp };
  }
  if (level.kind === 'speaking' && now - level.last < 200) return level;
  return { kind: 'quiet', since: Math.max(since, latest?.timestamp ?? 0) };
}
