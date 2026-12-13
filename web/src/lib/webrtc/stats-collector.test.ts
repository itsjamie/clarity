import { audioIssue, calculateBitrate, WebRtcStatsCollector } from './stats-collector';

describe('WebRTC counter deltas', () => {
  it('calculates bitrate from byte and timestamp deltas', () => {
    expect(calculateBitrate({ bytes: 1_000, timestamp: 1_000 }, 3_000, 3_000)).toBe(8_000);
  });

  it('tolerates missing values, counter resets, and zero intervals', () => {
    expect(calculateBitrate(null, 3_000, 3_000)).toBeUndefined();
    expect(calculateBitrate({ bytes: 3_000, timestamp: 1_000 }, 1_000, 3_000)).toBeUndefined();
    expect(calculateBitrate({ bytes: 1_000, timestamp: 3_000 }, 2_000, 3_000)).toBeUndefined();
  });
});

describe('WebRTC stats polling', () => {
  const reports = (timestamp: number) => [
    { id: 'v', type: 'inbound-rtp', kind: 'video', bytesReceived: timestamp * 100, timestamp },
  ];

  it('detects a fresh interruption immediately after the audio counters reset', async () => {
    const getStats = vi.fn();
    const collector = new WebRtcStatsCollector({ getStats } as unknown as RTCPeerConnection, 'inbound', vi.fn());
    for (const interruptionCount of [8, 0, 1]) {
      getStats.mockResolvedValueOnce([...reports(1), {
        id: 'a', type: 'inbound-rtp', kind: 'audio', interruptionCount,
      }]);
      const history = (await collector.sample())?.audioHistory ?? [];
      expect(audioIssue(history)).toBe(interruptionCount === 1 ? 'Recent audio interruption' : null);
    }
  });

  it('discards a pending read on stop, including its bitrate baseline', async () => {
    const getStats = vi.fn().mockResolvedValueOnce(reports(1)).mockResolvedValue(reports(2));
    const connection = { getStats } as unknown as RTCPeerConnection;
    const publish = vi.fn();
    const collector = new WebRtcStatsCollector(connection, 'inbound', publish);
    const pending = collector.sample();
    collector.stop();
    expect(await pending).toBeNull();
    expect(publish).not.toHaveBeenCalled();
    expect((await collector.sample())?.bitrate).toBeUndefined();
  });

  it('ignores superseded samples and recovers after a failed read', async () => {
    const getStats = vi.fn().mockRejectedValueOnce(new Error('closed')).mockResolvedValue(reports(1));
    const publish = vi.fn();
    const collector = new WebRtcStatsCollector({ getStats } as unknown as RTCPeerConnection, 'inbound', publish);
    expect(await collector.sample()).toBeNull();
    const older = collector.sample();
    const newer = collector.sample();
    expect(await older).toBeNull();
    expect(await newer).not.toBeNull();
    expect(publish).toHaveBeenCalledTimes(1);
  });
});

it('shows recent audio issues without flagging old losses or counter resets', () => {
  const baseline = { at: 1, concealedSamples: 3000, interruptions: 1, jitterMs: 40 };
  expect(audioIssue([])).toBeNull();
  expect(audioIssue([baseline])).toBeNull();
  expect(audioIssue([baseline, { at: 1000, concealedSamples: 0 }])).toBeNull();
  expect(audioIssue([baseline, { at: 1000, concealedSamples: 5400 }])).toMatch(/decoder/);
  expect(audioIssue([baseline, { at: 1000, interruptions: 2 }])).toMatch(/interruption/);
  expect(audioIssue([baseline, { at: 1000, jitterMs: 35 }])).toMatch(/jitter/);
  expect(audioIssue([baseline, { at: 7000, jitterMs: 35 }])).toBeNull();
});
