import type { Room } from 'livekit-client';
import { afterEach, expect, it, vi } from 'vitest';
import { SharePublisher } from './share-publisher';

afterEach(() => { vi.unstubAllGlobals(); });

function setup() {
  const video = Object.assign(new EventTarget(), { stop: vi.fn(), enabled: true });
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
