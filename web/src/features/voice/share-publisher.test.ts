import type { Room } from 'livekit-client';
import { afterEach, expect, it, vi } from 'vitest';
import { SharePublisher } from './share-publisher';

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function setup(width = 1920, height = 1080) {
  const video = Object.assign(new EventTarget(), {
    contentHint: '',
    getSettings: () => ({ width, height }), stop: vi.fn(), enabled: true,
  });
  const sound = { stop: vi.fn(), enabled: true };
  const stream = { getTracks: () => [video, sound], getVideoTracks: () => [video], getAudioTracks: () => [sound] };
  const getDisplayMedia = vi.fn().mockResolvedValue(stream);
  vi.stubGlobal('navigator', { mediaDevices: { getDisplayMedia } });
  const publishTrack = vi.fn().mockImplementation((track: unknown) =>
    Promise.resolve({ track, mute: vi.fn().mockResolvedValue(undefined) }));
  const unpublishTrack = vi.fn().mockResolvedValue(undefined);
  const publisher = new SharePublisher({ localParticipant: { publishTrack, unpublishTrack } } as unknown as Room, vi.fn());
  return { publisher, video, sound, getDisplayMedia, publishTrack, unpublishTrack };
}

it('retires a late display grant before it can publish', async () => {
  const { publisher, video, sound, publishTrack } = setup();
  const pending = publisher.start('text', true);
  publisher.dispose();
  await pending;
  expect(video.stop).toHaveBeenCalled();
  expect(sound.stop).toHaveBeenCalled();
  expect(publishTrack).not.toHaveBeenCalled();
});

it('waits for a slow choice in the picker but not for a stuck publication', async () => {
  vi.useFakeTimers();
  const { publisher, video, getDisplayMedia, publishTrack } = setup();
  const stream: unknown = await getDisplayMedia();
  let choose!: () => void;
  getDisplayMedia.mockReturnValueOnce(new Promise(resolve => { choose = () => resolve(stream); }));
  publishTrack.mockReturnValueOnce(new Promise(() => {}));
  void publisher.start('text', false);
  await vi.advanceTimersByTimeAsync(300_000);
  expect(publisher.snapshot.kind).toBe('requesting');
  choose();
  await vi.advanceTimersByTimeAsync(59_000);
  expect(publishTrack).toHaveBeenCalledOnce();
  expect(publisher.snapshot.kind).toBe('requesting');
  await vi.advanceTimersByTimeAsync(1_000);
  expect(publisher.snapshot).toEqual({ kind: 'failed', error: 'Screen sharing timed out.' });
  expect(video.stop).toHaveBeenCalled();
});

it('publishes the new source when the old window closes while choosing', async () => {
  const { publisher, video, getDisplayMedia, publishTrack, unpublishTrack } = setup();
  await publisher.start('text', false);
  const next = Object.assign(new EventTarget(), { contentHint: '', getSettings: () => ({}), stop: vi.fn(), enabled: true });
  let choose!: () => void;
  getDisplayMedia.mockReturnValueOnce(new Promise(resolve => {
    choose = () => resolve({ getTracks: () => [next], getVideoTracks: () => [next], getAudioTracks: () => [] });
  }));
  const pending = publisher.start('text', false);
  video.dispatchEvent(new Event('ended'));
  expect(video.stop).toHaveBeenCalled();
  expect(publisher.snapshot.kind).toBe('requesting');
  choose();
  await pending;
  expect(publisher.snapshot.kind).toBe('live');
  expect(unpublishTrack).toHaveBeenCalledWith(video);
  expect(publishTrack).toHaveBeenLastCalledWith(next, expect.anything());
  expect(next.stop).not.toHaveBeenCalled();
});

it('withdraws late video publication and never sends audio after stop', async () => {
  const { publisher, video, sound, publishTrack, unpublishTrack } = setup();
  let finish!: () => void;
  publishTrack.mockImplementationOnce(() => new Promise(resolve => { finish = () => resolve({ track: video }); }));
  const pending = publisher.start('motion', true);
  await vi.waitFor(() => expect(publishTrack).toHaveBeenCalled());
  publisher.stop();
  expect(video.stop).toHaveBeenCalled();
  expect(sound.stop).toHaveBeenCalled();
  finish();
  await pending;
  await vi.waitFor(() => expect(unpublishTrack).toHaveBeenCalledWith(video));
  expect(publishTrack).toHaveBeenCalledTimes(1);
  expect(publisher.snapshot.kind).toBe('idle');
});

it('pauses both tracks immediately and stops both when the captured surface ends', async () => {
  const { publisher, video, sound, unpublishTrack } = setup();
  await publisher.start('text', true);
  publisher.pause(true);
  expect(video.enabled).toBe(false);
  expect(sound.enabled).toBe(false);
  video.dispatchEvent(new Event('ended'));
  expect(sound.stop).toHaveBeenCalled();
  await vi.waitFor(() => expect(unpublishTrack).toHaveBeenCalledTimes(2));
});

it('preserves HD glyph detail on the low rate text layer', async () => {
  const { publisher, video, publishTrack } = setup();
  await publisher.start('text', false);
  expect(video.contentHint).toBe('motion');
  expect(publishTrack).toHaveBeenCalledWith(video, expect.objectContaining({
    screenShareEncoding: { priority: 'low', maxBitrate: 4_000_000, maxFramerate: 30 },
    screenShareSimulcastLayers: [expect.objectContaining({
      width: 1920, height: 1080,
      encoding: { maxFramerate: 5, maxBitrate: 225_000, priority: 'low' },
    })],
    degradationPreference: 'maintain-resolution',
  }));
  publisher.stop();
});

it.each([[1920, 1080], [720, 1280]])('bounds Motion fallback for %ix%i without capping the high layer', async (width, height) => {
  const { publisher, video, publishTrack } = setup(width, height);
  await publisher.start('motion', false);
  expect(video.contentHint).toBe('motion');
  expect(publishTrack).toHaveBeenCalledWith(video, expect.objectContaining({
    screenShareEncoding: { priority: 'low', maxBitrate: 6_000_000, maxFramerate: 60 },
    screenShareSimulcastLayers: [expect.objectContaining({
      width: width / 2, height: height / 2,
      encoding: { maxFramerate: 24, maxBitrate: 200_000, priority: 'low' },
    })],
    degradationPreference: 'maintain-framerate',
  }));
  publisher.stop();
});

it.each([
  ['motion', 640, 360], ['text', 640, 360],
] as const)('keeps the default smaller layer for %s at %ix%i', async (profile, width, height) => {
  const { publisher, video, publishTrack } = setup(width, height);
  await publisher.start(profile, false);
  expect(video.contentHint).toBe(profile);
  expect(publishTrack).toHaveBeenCalledWith(video, expect.objectContaining({
    simulcast: true, screenShareSimulcastLayers: undefined,
  }));
  publisher.stop();
});
