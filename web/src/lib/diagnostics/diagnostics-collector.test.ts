import { DiagnosticsCollector, mediaSummary } from './diagnostics-collector';

describe('sanitized diagnostics export', () => {
  it('reports audio and video health without raw peer or device metadata', () => {
    const sample = {
      sampledAt: 0, candidatePath: 'direct' as const, bitrate: 1_200_000, roundTripTimeMs: 32,
      audio: { concealedSamples: 960, interruptions: 1 }, deviceLabel: 'private',
    };
    const report = new DiagnosticsCollector().export({ media: mediaSummary(sample) });
    expect(report.context.media).toMatchObject({
      path: 'direct', bitrateKbps: 1200, rttMs: 32, audio: { concealedSamples: 960, interruptions: 1 },
    });
    expect(JSON.stringify(report)).not.toContain('private');
    expect(mediaSummary(null)).toBeNull();
  });

  it('excludes secrets, signaling bodies, fragments, and IP addresses', () => {
    const collector = new DiagnosticsCollector();
    collector.record('signal', {
      resumeToken: 'token',
      sdp: 'raw',
      candidate: 'candidate:1 1 UDP 1 192.0.2.1',
      page: 'https://example.test/r/room#viewer-secret',
    });
    const json = JSON.stringify(collector.export({ address: '2001:db8::1' }));
    expect(json).not.toContain('viewer-secret');
    expect(json).not.toContain('192.0.2.1');
    expect(json).not.toContain('2001:db8::1');
    expect(json).not.toContain('raw');
    expect(json).not.toContain('token');
  });
});
