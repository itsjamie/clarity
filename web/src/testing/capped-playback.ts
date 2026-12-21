type Interval = {
  motion: number; motionHeight: number; motionFps: number; moving: boolean;
  textFrames: number; motionFreezeMs: number; lost: number;
  maxConcealPct: number; sharedConcealPct: number;
  microphoneKbps: number; sharedAudioKbps: number;
};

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
