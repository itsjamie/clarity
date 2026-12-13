import { audioLimit, audioRateTransition as step } from './audio-rate-machine';
import { applyAudioPriority } from './audio-priority';
import { WebRtcStatsCollector } from './stats-collector';

it('protects audio until video bottoms out for six seconds and restores it first', () => {
  const full = { kind: 'full' } as const;
  expect(step(full, false, 500_000, 0)).toEqual(full);
  expect(step(full, true, 715_000, 0)).toEqual(full);
  const timing = step(full, true, 660_000, 100);
  expect(timing.kind).toBe('timing');
  expect(audioLimit(step(timing, true, 660_000, 6099))).toBe(128_000);
  expect(step(timing, true, undefined, 6000)).toEqual(full);
  expect(step(timing, false, 660_000, 6000)).toEqual(full);
  const reduced = step(timing, true, 660_000, 6100);
  expect(audioLimit(reduced)).toBe(64_000);
  expect(step(reduced, true, 720_000, 6200)).toEqual(reduced);
  expect(step(reduced, true, 728_000, 6300)).toEqual(full);
  expect(step(reduced, false, 650_000, 6400)).toEqual(full);
});

it('retries a rejected priority hint with a fresh bitrate transaction', async () => {
  const calls: unknown[] = [];
  const sender = {
    getParameters: () => ({ encodings: [{}] }),
    setParameters: (parameters: RTCRtpSendParameters) => {
      calls.push(parameters.encodings[0]);
      if (calls.length === 1) return Promise.reject(new Error('unsupported priority'));
      return Promise.resolve();
    },
  } as unknown as RTCRtpSender;
  expect(await applyAudioPriority(sender, 128_000)).toBe(true);
  expect(calls).toEqual([{ priority: 'high', networkPriority: 'high', maxBitrate: 128_000 }, { maxBitrate: 128_000 }]);
});

it('keeps audio loss and concealment separate from video', async () => {
  const connection = {
    getStats: () => Promise.resolve([
      { id: 'v', type: 'inbound-rtp', kind: 'video', packetsLost: 9 },
      { id: 'a', type: 'inbound-rtp', kind: 'audio', packetsLost: 2, jitter: 0.015,
        concealedSamples: 960, interruptionCount: 1, totalInterruptionDuration: 0.25 },
    ]),
  } as unknown as RTCPeerConnection;
  const result = await new WebRtcStatsCollector(connection, 'inbound', () => undefined).sample();
  expect(result?.packetsLost).toBe(9);
  expect(result?.audio).toMatchObject({ packetsLost: 2, jitterMs: 15, concealedSamples: 960, interruptions: 1, interruptionMs: 250 });
});
