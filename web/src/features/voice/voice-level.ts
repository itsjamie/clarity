import { measure, playoutTime, type Level } from './voice-level-machine';

async function levels(receiver: RTCRtpReceiver) {
  const sources = receiver.getSynchronizationSources().map(({ source, timestamp, audioLevel }) => ({
    source, timestamp: playoutTime(timestamp, performance.timeOrigin), audioLevel,
  }));
  if (!sources.some(item => item.audioLevel === undefined)) return sources;
  // Some forwarded tracks have no audio-level RTP extension. The receiver
  // can still expose its own decoded levels. Match the same SSRC only.
  try {
    const report = await receiver.getStats();
    report.forEach((row: RTCInboundRtpStreamStats) => {
      if (row.type !== 'inbound-rtp' || row.kind !== 'audio' || typeof row.audioLevel !== 'number') return;
      const source = sources.find(item => item.source === row.ssrc);
      if (source) source.audioLevel ??= row.audioLevel;
    });
  } catch {
    // A current packet with no measurement can use the active-speaker signal.
  }
  return sources;
}

/** The receiver exposes levels for the packets scheduled for playout. No new
 * microphone, AudioContext or second playback element is needed. */
export function observeVoice(receiver: RTCRtpReceiver, playing: () => boolean, changed: () => void) {
  let level: Level = { kind: 'quiet', since: performance.now() };
  const reset = () => { level = measure(level, { kind: 'reset', now: performance.now() }); };
  const lifetime = new AbortController();
  const sample = async () => {
    const before = level;
    if (!playing()) reset();
    else {
      try {
        const sources = await levels(receiver);
        if (before === level && playing()) {
          level = measure(level, { kind: 'sample', now: performance.now(), sources });
        }
      } catch {
        // Some engines expose the method but cannot read levels.
        if (before === level) level = { kind: 'fallback', since: performance.now() };
      }
    }
    if (lifetime.signal.aborted) return;
    // At most one read per receiver can be in flight.
    timer = window.setTimeout(() => void sample(), 50);
    if (before.kind !== level.kind) changed();
  };
  let timer = window.setTimeout(() => void sample(), 50);
  return {
    reset,
    speaking: (fallback: boolean) => level.kind === 'fallback' ? fallback : level.kind === 'speaking',
    stop: () => { lifetime.abort(); window.clearTimeout(timer); },
  };
}
