/** One selected publication starts in auto. Audible microphone loss
 * limits all automatic views, video loss limits only its own view.
 * Packets that were sent again in time are no loss, unless there are more
 * than one in eight. Then the connection is too narrow.
 * Three healthy windows release the cap. When the decoder exposes a
 * frame counter it must advance in each window. A still picture sends too
 * few packets for a loss rate. Such a window is healthy if it lost nothing,
 * and one without any packets neither counts nor breaks the streak. A manual low selection persists
 * until Auto is chosen. Removing the subscription discards this machine. */
export type ShareQuality =
  | { kind: 'auto' }
  | { kind: 'saving' }
  | { kind: 'limited'; reason: 'speech' | 'video'; healthy: number };

type Event = { kind: 'auto' } | { kind: 'saving' } |
  { kind: 'sample'; speech: boolean; loss?: number; decoded?: number; quiet?: Quiet };
type Quiet = 'clean' | 'idle';

export function adapt(state: ShareQuality, event: Event): ShareQuality {
  if (event.kind === 'saving') return { kind: 'saving' };
  if (event.kind === 'auto') return state.kind === 'saving' ? { kind: 'auto' } : state;
  if (state.kind === 'saving') return state;
  if (event.speech || (event.loss ?? 0) >= 0.05) {
    return { kind: 'limited', reason: event.speech ? 'speech' : 'video', healthy: 0 };
  }
  if (state.kind !== 'limited') return state;
  if (event.quiet === 'idle') return state;
  const clean = event.quiet === 'clean' || (event.loss !== undefined && event.loss <= 0.01);
  if (!clean || event.decoded === 0) return { ...state, healthy: 0 };
  return state.healthy >= 2 ? { kind: 'auto' } : { ...state, healthy: state.healthy + 1 };
}

export type Counters = Pick<RTCInboundRtpStreamStats,
  'ssrc' | 'timestamp' | 'bytesReceived' | 'packetsReceived' | 'packetsLost' |
  'retransmittedPacketsReceived' | 'framesDecoded'>;

export function interval(now: Counters, before?: Counters) {
  if (!before || before.ssrc !== now.ssrc) return {};
  const ms = now.timestamp - before.timestamp;
  if (now.packetsReceived === undefined || before.packetsReceived === undefined ||
      now.bytesReceived === undefined || before.bytesReceived === undefined) return {};
  const received = now.packetsReceived - before.packetsReceived;
  const bytes = now.bytesReceived - before.bytesReceived;
  if (ms <= 0 || ms > 12_000 || received < 0 || bytes < 0) return {};
  const missed = now.packetsLost === undefined || before.packetsLost === undefined
    ? undefined : Math.max(0, now.packetsLost - before.packetsLost);
  const total = received + (missed ?? 0);
  const few = total < 10;
  // Browsers count what was sent again as lost, too.
  const again = Math.max(0, (now.retransmittedPacketsReceived ?? 0) - (before.retransmittedPacketsReceived ?? 0));
  const lost = missed !== undefined && (few || missed * 8 <= total) ? Math.max(0, missed - again) : missed;
  const frames = now.framesDecoded !== undefined && before.framesDecoded !== undefined
    ? now.framesDecoded - before.framesDecoded : undefined;
  const quiet: Quiet | undefined = lost !== 0 || !few ? undefined : total ? 'clean' : 'idle';
  return {
    quiet,
    loss: lost !== undefined && !few ? lost / total : undefined,
    // A reset is not evidence of progress. Preserve the loss-only
    // fallback for browsers which never report decoded frames.
    decoded: now.framesDecoded === undefined && before.framesDecoded === undefined
      ? undefined : Math.max(0, frames ?? 0),
    fps: frames === undefined || frames < 0 ? undefined : Math.round(frames * 1000 / ms),
    kbps: Math.round(bytes * 8 / ms),
  };
}
