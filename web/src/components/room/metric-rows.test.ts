import { metricRows } from './metric-rows';

describe('metricRows', () => {
  it('names each thing it measured and leaves the rest open', () => {
    expect(metricRows({
      candidatePath: 'relay', bitrate: 12_000_000, frameWidth: 2560, frameHeight: 1440,
      framesPerSecond: 29.8, roundTripTimeMs: 23.6, codec: 'video/AV1', sampledAt: 1,
    })).toEqual([
      ['Connection', 'Through the server'],
      ['Bitrate', '12.0 Mbps'],
      ['Picture', '2560 × 1440'],
      ['Frame rate', '30 fps'],
      ['Round trip', '24 ms'],
      ['Packet loss', null],
      ['Video codec', 'AV1'],
    ]);
  });

  it('says nothing before the first measurement', () => {
    expect(metricRows(null).every(([, value]) => value === null)).toBe(true);
  });

  it('adds what this browser counts about shared sound', () => {
    const sound = metricRows({
      candidatePath: 'direct', sampledAt: 1,
      audio: { packetsLost: 3, jitterMs: 1.24, concealedSamples: 960, interruptions: 2, interruptionMs: 118 },
    }).slice(-4);
    expect(sound).toEqual([
      ['Sound packets lost', '3'],
      ['Sound jitter', '1.2 ms'],
      ['Sound filled in', '960 samples'],
      ['Sound gaps', '2, 118 ms'],
    ]);
  });
});
