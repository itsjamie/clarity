import { Track, VideoQuality, type Room } from 'livekit-client';
import { expect, it, vi } from 'vitest';
import type { ScreenChannel } from './screen-channel';
import { ShareViewer } from './share-viewer';

function screen(id: string) {
  return {
    trackSid: id, source: Track.Source.ScreenShare, kind: Track.Kind.Video, isMuted: false,
    track: { mediaStreamTrack: { id } }, setSubscribed: vi.fn(), setVideoQuality: vi.fn(),
  };
}

function report(step: number, losses: number[], decoded?: number) {
  return [new Map(['a','b','mic'].map((id, index) => [id, {
    type: 'inbound-rtp', trackIdentifier: id, ssrc: index, timestamp: step * 2000,
    bytesReceived: 10000 * step, packetsReceived: 90 * step, packetsLost: losses[index],
    framesDecoded: id === 'a' ? decoded : undefined,
  }])) as unknown as RTCStatsReport];
}

const period = Symbol();
const audiblePeriod = () => period;

function watchingBoth() {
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
  viewer.sampler(audiblePeriod)!(report(1, [0, 0, 0]));
  return { viewer, a, b, mic };
}

it('keeps what is watched in the order it was chosen, whoever came first', () => {
  const [a, b, c] = ['a', 'b', 'c'].map(screen) as [ReturnType<typeof screen>, ReturnType<typeof screen>, ReturnType<typeof screen>];
  const room = { remoteParticipants: new Map([a, b, c].map(item => [item.trackSid, { trackPublications: new Map([['video', item]]) }])) } as unknown as Room;
  const viewer = new ShareViewer(room, vi.fn());
  const order = () => viewer.snapshot.map(({ id, watching }) => watching ? id + '!' : id);
  expect(order()).toEqual(['a', 'b', 'c']);
  viewer.watch('c', true);
  viewer.watch('a', true);
  expect(order()).toEqual(['c!', 'a!', 'b']);
  viewer.watch('b', true, 'c');
  expect(order()).toEqual(['b!', 'a!', 'c']);
  expect(c.setSubscribed.mock.calls).toEqual([[true], [false]]);
  expect(a.setSubscribed.mock.calls).toEqual([[true]]);
  viewer.watch('b', false);
  expect(order()).toEqual(['a!', 'b', 'c']);
});

it('silences a paused screen before its separate display audio mute arrives', () => {
  const video = screen('a');
  const audio = {
    source: Track.Source.ScreenShareAudio, kind: Track.Kind.Audio, isEnabled: true,
    track: { mediaStreamTrack: { id: 'sound' } },
    setSubscribed: vi.fn(), setEnabled: vi.fn(function (this: { isEnabled: boolean }, value: boolean) {
      this.isEnabled = value;
    }),
  };
  const tracks = new Map<string, unknown>([['video', video], ['audio', audio]]);
  const room = { remoteParticipants: new Map([['alice', { trackPublications: tracks }]]) } as unknown as Room;
  const viewer = new ShareViewer(room, vi.fn());
  const attach = vi.spyOn(viewer.audio, 'attach').mockImplementation(() => {});
  const detach = vi.spyOn(viewer.audio, 'detach');
  viewer.watch('a', true);
  viewer.volume('a', 45, false);
  video.isMuted = true;
  viewer.sync();
  expect(detach).toHaveBeenCalledWith(audio.track);
  expect(audio.isEnabled).toBe(false);
  attach.mockClear();
  viewer.volume('a', 70, false);
  viewer.sync();
  expect(attach).not.toHaveBeenCalledWith(audio.track, 'a');
  expect(audio.isEnabled).toBe(false);
  video.isMuted = false;
  viewer.sync();
  expect(attach).toHaveBeenCalledWith(audio.track, 'a');
  expect(audio.isEnabled).toBe(true);
  expect(viewer.snapshot[0]?.volume).toBe(70);
  expect(audio.setSubscribed.mock.calls).toEqual([[true]]);
});

it('retires the previous audio path on handoff and ignores late tracks after Stop', () => {
  const video = screen('a');
  const peer = { mediaStreamTrack: { id: 'peer' } };
  const forwarded = { mediaStreamTrack: { id: 'server' } };
  const audio = {
    source: Track.Source.ScreenShareAudio, kind: Track.Kind.Audio, isEnabled: true,
    track: peer, setSubscribed: vi.fn(), setEnabled: vi.fn(),
  };
  const tracks = new Map<string, unknown>([['video', video], ['audio', audio]]);
  const room = { remoteParticipants: new Map([['alice', { trackPublications: tracks }]]) } as unknown as Room;
  const viewer = new ShareViewer(room, vi.fn());
  const attach = vi.spyOn(viewer.audio, 'attach').mockImplementation(() => {});
  const detach = vi.spyOn(viewer.audio, 'detach');
  viewer.watch('a', true);
  expect(attach).toHaveBeenLastCalledWith(peer, 'a');
  audio.track = forwarded;
  viewer.sync();
  expect(detach).toHaveBeenLastCalledWith(peer);
  expect(attach).toHaveBeenLastCalledWith(forwarded, 'a');
  viewer.watch('a', false);
  expect(detach).toHaveBeenLastCalledWith(forwarded);
  attach.mockClear();
  audio.track = peer;
  viewer.sync();
  expect(attach).not.toHaveBeenCalled();
  expect(audio.setSubscribed.mock.calls).toEqual([[true], [false]]);
});

it('takes a screen whose sound alone is muted for one without sound', () => {
  const video = screen('a');
  const audio = { source: Track.Source.ScreenShareAudio, kind: Track.Kind.Audio, isMuted: false };
  const tracks = new Map<string, unknown>([['video', video], ['audio', audio]]);
  const room = { remoteParticipants: new Map([['alice', { trackPublications: tracks }]]) } as unknown as Room;
  const heard = () => new ShareViewer(room, vi.fn()).snapshot[0]?.hasAudio;
  expect(heard()).toBe(true);
  audio.isMuted = true;
  expect(heard()).toBe(false);
  video.isMuted = true;
  expect(heard()).toBe(true);
  tracks.delete('audio');
  expect(heard()).toBe(false);
});

it('starts a fresh speech baseline after all watched screens pause', () => {
  const { viewer, a, b } = watchingBoth();
  a.isMuted = b.isMuted = true;
  viewer.sync();
  a.isMuted = b.isMuted = false;
  viewer.sync();
  viewer.sampler(audiblePeriod)!(report(2, [0, 0, 10]));
  for (const screen of [a, b]) expect(screen.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  viewer.sampler(audiblePeriod)!(report(3, [0, 0, 20]));
  for (const screen of [a, b]) expect(screen.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
});

it('drops pending stats and recovery progress only for the paused screen', () => {
  const { viewer, a, b } = watchingBoth();
  for (const step of [2, 3, 4]) viewer.sampler(audiblePeriod)!(report(step, [10, 10, 0]));
  const late = viewer.sampler(audiblePeriod)!;
  a.isMuted = true;
  viewer.sync();
  a.isMuted = false;
  viewer.sync();
  late(report(5, [10, 10, 0]));
  expect(viewer.snapshot[0]).toMatchObject({ quality: { kind: 'limited', healthy: 0 }, stats: undefined });
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  for (const step of [6, 7, 8]) viewer.sampler(audiblePeriod)!(report(step, [25, 10, 0]));
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  viewer.sampler(audiblePeriod)!(report(9, [25, 10, 0]));
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
});

it('pauses only silent display audio and applies the volume to a replacement publication', () => {
  const video = screen('a');
  const sound = () => ({
    source: Track.Source.ScreenShareAudio, kind: Track.Kind.Audio, isEnabled: true,
    setSubscribed: vi.fn(), setEnabled: vi.fn(function (this: { isEnabled: boolean }, value: boolean) {
      this.isEnabled = value;
    }),
  });
  const first = sound();
  const tracks = new Map<string, unknown>([['video', video], ['audio', first]]);
  const room = { remoteParticipants: new Map([['alice', { trackPublications: tracks }]]) } as unknown as Room;
  const viewer = new ShareViewer(room, vi.fn());
  viewer.watch('a', true);
  viewer.volume('a', 50, false);
  expect(first.setEnabled).not.toHaveBeenCalled();
  viewer.volume('a', 0, false);
  viewer.sync();
  expect(first.setEnabled.mock.calls).toEqual([[false]]);
  const replacement = sound();
  tracks.set('audio', replacement);
  viewer.sync();
  expect(first.setSubscribed).toHaveBeenLastCalledWith(false);
  viewer.volume('a', 1, false);
  expect(replacement.setEnabled.mock.calls).toEqual([[false], [true]]);
  expect(first.setEnabled.mock.calls).toEqual([[false]]);
  expect(video.setSubscribed.mock.calls).toEqual([[true]]);
  viewer.watch('a', false);
  viewer.volume('a', 0, false);
  expect(replacement.setEnabled).toHaveBeenCalledTimes(2);
});

it('does not upgrade a stalled decoder when RTP keeps arriving without loss', () => {
  const { viewer, a, b } = watchingBoth();
  const sample = (step: number, frames: number) =>
    viewer.sampler(audiblePeriod)!(report(step, [10, 10, 0], frames));
  sample(2, 100);
  sample(3, 101);
  sample(4, 102);
  sample(5, 102);
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  expect(viewer.snapshot[0]?.stats).toMatchObject({ loss: 0, fps: 0 });
  sample(6, 103);
  sample(7, 104);
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  sample(8, 105);
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
});

it.each([0, 1])('recovers screen %i despite renewed loss on the other screen', index => {
  const { viewer, a, b } = watchingBoth();
  for (const step of [2, 3, 4]) viewer.sampler(audiblePeriod)!(report(step, [10, 10, 0]));
  for (const screen of [a, b]) expect(screen.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  viewer.sampler(audiblePeriod)!(report(5, index === 0 ? [10, 20, 0] : [20, 10, 0]));
  expect((index === 0 ? a : b).setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  expect((index === 0 ? b : a).setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
});

it('starts a fresh loss interval when rewatching one of two screens', () => {
  const { viewer, a, b } = watchingBoth();
  viewer.watch('b', false);
  viewer.watch('b', true);
  viewer.sampler(audiblePeriod)!(report(2, [10, 10, 0]));
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  viewer.sampler(audiblePeriod)!(report(3, [10, 20, 0]));
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
});

it('ignores counters from replaced tracks even when the browser reuses IDs and SSRCs', () => {
  const { viewer, a, b, mic } = watchingBoth();
  const late = viewer.sampler(audiblePeriod)!;
  b.track = screen('b').track;
  mic.track = screen('mic').track;
  late(report(2, [0, 10, 10]));
  expect(viewer.snapshot.find(s => s.id === 'b')?.stats).toBeUndefined();
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  viewer.sampler(audiblePeriod)!(report(3, [0, 20, 20]));
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
});

it('caps just the affected publication for video loss and both for microphone loss', () => {
  const { viewer, a, b } = watchingBoth();
  viewer.sampler(audiblePeriod)!(report(2, [10, 0, 0]));
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  viewer.sampler(audiblePeriod)!(report(3, [10, 0, 10]));
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  for (const step of [4,5,6]) viewer.sampler(audiblePeriod)!(report(step, [10, 0, 10]));
  expect(a.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  const late = viewer.sampler(audiblePeriod)!;
  viewer.watch('b', false);
  viewer.watch('b', true);
  late(report(7, [10, 50, 10]));
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  viewer.quality('b', 'saving');
  expect(b.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  viewer.dispose();
  expect(viewer.sampler(audiblePeriod)).toBeUndefined();
});

it('takes a fresh baseline after playback restarts entirely between reads', () => {
  const { viewer, a, b } = watchingBoth();
  const resumed = Symbol();
  viewer.sampler(() => resumed)!(report(2, [0, 0, 10]));
  for (const screen of [a, b]) expect(screen.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  viewer.sampler(() => resumed)!(report(3, [0, 0, 20]));
  for (const screen of [a, b]) expect(screen.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
});

it.each([true, false])('ignores speech loss across a playback change (initially audible %s)', initial => {
  const { viewer, a, b } = watchingBoth();
  let audible = initial;
  const late = viewer.sampler(() => audible ? period : undefined)!;
  audible = !initial;
  late(report(2, [0, 0, 10]));
  viewer.sampler(audiblePeriod)!(report(3, [0, 0, 20]));
  for (const screen of [a, b]) expect(screen.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.HIGH);
  viewer.sampler(audiblePeriod)!(report(4, [0, 0, 30]));
  for (const screen of [a, b]) expect(screen.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
});

it('watches an offer before media exists, ignores stale publications and withdraws both selections', () => {
  const tracks = new Map<string, unknown>();
  const room = { remoteParticipants: new Map([['alice', { identity: 'alice', trackPublications: tracks }]]) } as unknown as Room;
  const viewer = new ShareViewer(room, vi.fn());
  const offer = vi.fn<ScreenChannel['offer']>(() => ({ kind: 'live', id: 'one', sound: true }));
  const select = vi.fn();
  viewer.screens = { offer, select } as unknown as ScreenChannel;
  viewer.watch('alice/one', true);
  expect(select).toHaveBeenCalledWith(['alice/one']);
  expect(viewer.snapshot[0]).toMatchObject({ id: 'alice/one', watching: true, hasAudio: true, track: undefined });
  const old = { ...screen('old'), trackName: 'clarity-screen-ended' };
  tracks.set('old', old);
  viewer.sync();
  expect(old.setSubscribed).not.toHaveBeenCalled();
  const video = { ...screen('video'), trackName: 'clarity-screen-one' };
  tracks.set('video', video);
  viewer.sync();
  expect(video.setSubscribed).toHaveBeenCalledWith(true);
  viewer.quality('alice/one', 'saving');
  expect(video.setVideoQuality).toHaveBeenLastCalledWith(VideoQuality.LOW);
  viewer.volume('alice/one', 25, false);
  offer.mockReturnValue({ kind: 'paused', id: 'one', sound: true });
  viewer.sync();
  expect(viewer.snapshot[0]).toMatchObject({ watching: true, volume: 25, paused: true });
  expect(select).toHaveBeenCalledOnce();
  offer.mockReturnValue(undefined);
  viewer.sync();
  expect(video.setSubscribed).toHaveBeenLastCalledWith(false);
  expect(select).toHaveBeenLastCalledWith([]);
  expect(viewer.snapshot).toEqual([]);
});
