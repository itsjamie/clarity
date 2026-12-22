import { expect, it } from 'vitest';
import { cappedPlayback, fullPlayback } from './capped-playback';

const sample = {
  motion: 960, motionHeight: 540, moving: true, motionFps: 10, textFrames: 1,
  motionFreezeMs: 450, lost: 2, maxConcealPct: 4, sharedConcealPct: 0,
  microphoneKbps: 620, sharedAudioKbps: 95,
};

it('does not count a burst after either screen stalls as full recovery', () => {
  const clear = { frameAgeMs: 20, events: [{ at: 200, quality: 'auto' }, { at: 400, width: 1920 }] };
  const stalled = { frameAgeMs: 10, events: [{ from: 100, at: 501, skippedCallbacks: 0 }] };
  const full = {
    motion: 1920, motionHeight: 1080, motionFps: 21, moving: true, motionFreezeMs: 0,
    text: 1920, textHeight: 1080, textFps: 8, limited: 0, fidelity: 0.81, timeline: [clear, clear],
  };
  expect(fullPlayback(full)).toBe(true);
  expect(fullPlayback({ ...full, textFps: 12 })).toBe(true);
  const missed = { frameAgeMs: 299, events: [{ from: 100, at: 501, skippedCallbacks: 3 }] };
  expect(fullPlayback({ ...full, timeline: [clear, missed] })).toBe(true);
  for (const change of [
    { motion: 960 }, { motionHeight: 540 }, { motionFps: 20 }, { moving: false }, { motionFreezeMs: 1 },
    { text: 960 }, { textHeight: 540 }, { textFps: 7 }, { textFps: 13 }, { limited: 1 }, { fidelity: 0.8 },
    { timeline: [clear] }, { timeline: [stalled, clear] }, { timeline: [clear, stalled] },
    { timeline: [clear, { ...clear, frameAgeMs: 300 }] },
  ]) expect(fullPlayback({ ...full, ...change })).toBe(false);
});

it('counts freezes and audio loss even when playback meets its target', () => {
  expect(cappedPlayback([sample, {
    ...sample, textFrames: 0, motionFreezeMs: 1200, lost: 5, maxConcealPct: 1,
    sharedConcealPct: 6, microphoneKbps: 660, sharedAudioKbps: 105,
  }])).toEqual({
    intervals: 2, passing: 1, noNewText: 1, freezeMs: 1650, lostMicPackets: 7,
    peakConcealPct: 4, peakSharedConcealPct: 6, meanMicKbps: 640, meanSharedKbps: 100,
  });
});

it('requires motion detail, both dimensions, frame rate and fresh text together', () => {
  expect(cappedPlayback([{ motion: 480 }, { motionHeight: 270 }, { motionFps: 9 },
    { moving: false }, { textFrames: 0 }].map(change => ({ ...sample, ...change }))).passing).toBe(0);
  expect(() => cappedPlayback([])).toThrow('Missing capped playback samples');
});
