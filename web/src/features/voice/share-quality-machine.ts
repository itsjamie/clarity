/** One selected publication starts in auto. Audible microphone loss
 * limits all automatic views, video loss limits only its own view.
 * Three healthy windows release the cap. When the decoder exposes a
 * frame counter it must advance in each window. A manual low selection persists
 * until Auto is chosen. Removing the subscription discards this machine. */
export type ShareQuality =
  | { kind: 'auto' }
  | { kind: 'saving' }
  | { kind: 'limited'; reason: 'speech' | 'video'; healthy: number };

type Event = { kind: 'auto' } | { kind: 'saving' } |
  { kind: 'sample'; speech: boolean; loss?: number; decoded?: number };

export function adapt(state: ShareQuality, event: Event): ShareQuality {
  if (event.kind === 'saving') return { kind: 'saving' };
  if (event.kind === 'auto') return state.kind === 'saving' ? { kind: 'auto' } : state;
  if (state.kind === 'saving') return state;
  if (event.speech || (event.loss ?? 0) >= 0.05) {
    return { kind: 'limited', reason: event.speech ? 'speech' : 'video', healthy: 0 };
  }
  if (state.kind !== 'limited') return state;
  if (event.loss === undefined || event.loss > 0.01 || event.decoded === 0) return { ...state, healthy: 0 };
  return state.healthy >= 2 ? { kind: 'auto' } : { ...state, healthy: state.healthy + 1 };
}

export type Counters = Pick<RTCInboundRtpStreamStats,
  'ssrc' | 'timestamp' | 'bytesReceived' | 'packetsReceived' | 'packetsLost' | 'framesDecoded'>;

export function interval(now: Counters, before?: Counters) {
  if (!before || before.ssrc !== now.ssrc) return {};
  const ms = now.timestamp - before.timestamp;
  if (now.packetsReceived === undefined || before.packetsReceived === undefined ||
      now.bytesReceived === undefined || before.bytesReceived === undefined) return {};
  const received = now.packetsReceived - before.packetsReceived;
  const bytes = now.bytesReceived - before.bytesReceived;
  if (ms <= 0 || ms > 12_000 || received < 0 || bytes < 0) return {};
  const lost = now.packetsLost === undefined || before.packetsLost === undefined
    ? undefined : Math.max(0, now.packetsLost - before.packetsLost);
  const total = received + (lost ?? 0);
  const frames = now.framesDecoded !== undefined && before.framesDecoded !== undefined
    ? now.framesDecoded - before.framesDecoded : undefined;
  return {
    loss: lost !== undefined && total >= 10 ? lost / total : undefined,
    // A reset is not evidence of progress. Preserve the loss-only
    // fallback for browsers which never report decoded frames.
    decoded: now.framesDecoded === undefined && before.framesDecoded === undefined
      ? undefined : Math.max(0, frames ?? 0),
    fps: frames === undefined || frames < 0 ? undefined : Math.round(frames * 1000 / ms),
    kbps: Math.round(bytes * 8 / ms),
  };
}
