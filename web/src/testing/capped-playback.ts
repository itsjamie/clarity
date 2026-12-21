type Interval = {
  motion: number; motionHeight: number; motionFps: number; moving: boolean;
  textFrames: number; motionFreezeMs: number; lost: number;
  maxConcealPct: number; sharedConcealPct: number;
  microphoneKbps: number; sharedAudioKbps: number;
};

type RecoveryInterval = Pick<Interval, 'motion' | 'motionHeight' | 'motionFps' | 'moving' | 'motionFreezeMs'> & {
  text: number; textHeight: number; textFps: number; limited: number; fidelity: number;
  timeline: readonly { frameAgeMs: number; events: readonly object[] }[];
};

// A burst of frames after a stall can meet the interval average. Require
// continuous presentation on both surfaces before counting recovery.
export function fullPlayback(p: RecoveryInterval) {
  return p.text === 1920 && p.textHeight === 1080 && p.motion === 1920 && p.motionHeight === 1080 &&
    p.limited === 0 && p.fidelity > 0.8 && p.moving && p.motionFps > 20 && p.textFps >= 8 && p.textFps <= 12 &&
    p.motionFreezeMs === 0 && p.timeline.length === 2 &&
    p.timeline.every(trace => trace.frameAgeMs < 300 && trace.events.every(event =>
      !('skippedCallbacks' in event) || event.skippedCallbacks !== 0));
}

// Completed freezes can span intervals. Include every interval, even
// those where playback resumed in time to pass the frame-rate check.
export function cappedPlayback(samples: readonly Interval[]) {
  if (!samples.length) throw new Error('Missing capped playback samples');
  const mean = (key: 'microphoneKbps' | 'sharedAudioKbps') =>
    Math.round(samples.reduce((sum, p) => sum + p[key], 0) / samples.length);
  return {
    intervals: samples.length,
    passing: samples.filter(p => p.motion === 960 && p.motionHeight === 540 && p.moving &&
      p.motionFps >= 10 && p.textFrames > 0).length,
    noNewText: samples.filter(p => p.textFrames <= 0).length,
    freezeMs: samples.reduce((sum, p) => sum + p.motionFreezeMs, 0),
    peakConcealPct: Math.max(...samples.map(p => p.maxConcealPct)),
    peakSharedConcealPct: Math.max(...samples.map(p => p.sharedConcealPct)),
    lostMicPackets: samples.reduce((sum, p) => sum + p.lost, 0),
    meanMicKbps: mean('microphoneKbps'),
    meanSharedKbps: mean('sharedAudioKbps'),
  };
}
