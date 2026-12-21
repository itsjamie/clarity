import { Track, VideoQuality, type Room } from 'livekit-client';
import { expect, it, vi } from 'vitest';
import { ShareViewer } from './share-viewer';

function screen(id: string) {
  return {
    trackSid: id, source: Track.Source.ScreenShare, kind: Track.Kind.Video,
    track: { mediaStreamTrack: { id } }, setSubscribed: vi.fn(), setVideoQuality: vi.fn(),
  };
}

function report(step: number, losses: number[]) {
  return [new Map(['a','b','mic'].map((id, index) => [id, {
    type: 'inbound-rtp', trackIdentifier: id, ssrc: index, timestamp: step * 2000,
    bytesReceived: 10000 * step, packetsReceived: 90 * step, packetsLost: losses[index],
  }])) as unknown as RTCStatsReport];
}

it('caps just the affected publication for video loss and both for microphone loss', () => {
  const a = screen('a');
  const b = screen('b');
  const mic = { ...screen('mic'), kind: Track.Kind.Audio, source: Track.Source.Microphone };
  const room = { remoteParticipants: new Map([
    ['alice', { trackPublications: new Map([['a', a], ['mic', mic]]) }],
    ['bob', { trackPublications: new Map([['b', b]]) }],
  ]) } as unknown as Room;
  const viewer = new ShareViewer(room, vi.fn());
  viewer.watch('a', true);
  viewer.watch('b', true);
  viewer.sampler()!(report(1, [0, 0, 0]));
  viewer.sampler()!(report(2, [10, 0, 0]));
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  viewer.sampler()!(report(3, [10, 0, 10]));
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  for (const step of [4,5,6]) viewer.sampler()!(report(step, [10, 0, 10]));
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  const late = viewer.sampler()!;
  viewer.watch('b', false);
  viewer.watch('b', true);
  late(report(7, [10, 50, 10]));
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  viewer.quality('b', 'saving');
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  viewer.dispose();
  expect(viewer.sampler()).toBeUndefined();
});
