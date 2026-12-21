import { expect, it } from 'vitest';
import { cappedPlayback } from './capped-playback';

const sample = {
  motion: 960, motionHeight: 540, moving: true, motionFps: 10, textFrames: 1,
  motionFreezeMs: 450, lost: 2, maxConcealPct: 4, sharedConcealPct: 0,
  microphoneKbps: 620, sharedAudioKbps: 95,
};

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
