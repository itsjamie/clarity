import type { Room } from 'livekit-client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ScreenChannel } from './screen-channel';
import { SharePublisher } from './share-publisher';

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

type Fake = ReturnType<typeof picture>;

function picture(settings: MediaTrackSettings = { width: 1920, height: 1080 }) {
  return Object.assign(new EventTarget(), {
    contentHint: '', label: 'screen:0:0', readyState: 'live', getSettings: () => settings, stop: vi.fn(), enabled: true,
  });
}

/** What the browser hands over when someone picks a source. */
function source(video = picture(), sound?: ReturnType<typeof noise>) {
  return {
    getTracks: () => sound ? [video, sound] : [video], getVideoTracks: () => [video],
    getAudioTracks: () => sound ? [sound] : [],
  };
}

const noise = () => Object.assign(new EventTarget(), { stop: vi.fn(), enabled: true });

function setup(width = 1920, height = 1080) {
  const video = picture({ width, height });
  const sound = noise();
  const log: string[] = [];
  const getDisplayMedia = vi.fn().mockResolvedValue(source(video, sound));
  vi.stubGlobal('navigator', { mediaDevices: { getDisplayMedia } });
  const publications: ReturnType<typeof publication>[] = [];
  const publication = (raw: unknown) => {
    const name = publications.length ? 'sound' : 'picture';
    let muted = false;
    const track = {
      mediaStreamTrack: raw,
      publishOptions: undefined as unknown, lastEncodedDimensions: { width, height } as unknown,
      setDegradationPreference: vi.fn().mockResolvedValue(undefined),
      replaceTrack: vi.fn((next: unknown) => { track.mediaStreamTrack = next; return Promise.resolve(track); }),
    };
    // Like LiveKit, which leaves a track alone that it did not mute itself.
    const turn = (off: boolean) => vi.fn(() => {
      log.push(name + (off ? ' muted' : ' unmuted'));
      if (muted !== off) (track.mediaStreamTrack as Fake).enabled = !(muted = off);
      return Promise.resolve();
    });
    return { track, videoTrack: track, audioTrack: track, mute: turn(true), unmute: turn(false) };
  };
  const publishTrack = vi.fn((raw: unknown) => {
    const made = publication(raw);
    publications.push(made);
    return Promise.resolve(made);
  });
  const unpublishTrack = vi.fn().mockResolvedValue(undefined);
  const localParticipant = { publishTrack, unpublishTrack, on: vi.fn(), off: vi.fn() };
  const publisher = new SharePublisher({ localParticipant } as unknown as Room, vi.fn());
  /** Opens the picker and decides later. */
  const pick = (audio = false) => {
    let choose!: (chosen?: ReturnType<typeof source>) => void;
    let refuse!: (error: Error) => void;
    getDisplayMedia.mockReturnValueOnce(new Promise((resolve, reject) => {
      choose = (chosen = source()) => resolve(chosen);
      refuse = reject;
    }));
    return { done: publisher.start('text', audio), choose, refuse };
  };
  const state = () => publisher.snapshot;
  return { publisher, video, sound, log, getDisplayMedia, publishTrack, unpublishTrack, publications, pick, state };
}

describe('sharing a screen', () => {
  it('announces only metadata, preserves quality options and retires the ID on Stop', async () => {
    const { publisher, pick, video, sound, publishTrack } = setup();
    const share = vi.fn<ScreenChannel['share']>();
    publisher.screens = { share };
    const first = pick(true);
    first.choose(source(video, sound));
    await first.done;
    const screen = share.mock.calls[0]![0]!;
    expect(screen).toMatchObject({ paused: false, video, audio: sound, settings: { simulcast: true } });
    publisher.pause(true);
    expect(share).toHaveBeenLastCalledWith(expect.objectContaining({ id: screen.id, paused: true }));
    const next = pick();
    next.choose();
    await next.done;
    expect(share).toHaveBeenLastCalledWith(expect.objectContaining({ id: screen.id, paused: false }));
    publisher.stop();
    expect(share).toHaveBeenLastCalledWith();
    const restart = pick();
    restart.choose();
    await restart.done;
    expect(share.mock.calls.at(-1)?.[0]?.id).not.toBe(screen.id);
    expect(publishTrack).not.toHaveBeenCalled();
    publisher.dispose();
  });

  it('a screen needs a watch for both picture and sound, even after unpausing', async () => {
    const { publisher, publishTrack, video, sound } = setup();
    const publish = publishTrack.getMockImplementation()!;
    const sender = () => ({ replaceTrack: vi.fn().mockResolvedValue(undefined), getParameters: () => ({ encodings: [] }) });
    const picture = sender();
    const audio = sender();
    publishTrack.mockImplementation(async raw => {
      const publication = await publish(raw);
      Object.assign(publication.track, { sender: raw === video ? picture : audio });
      return { ...publication, trackSid: raw === video ? 'screen' : 'sound' };
    });
    const watch = (trackSid: string, enabled: boolean, occupied = true) => publisher.subscription({
      kind: 'quality', occupied, update: { trackSid, subscribedCodecs: [{ qualities: [{ enabled }] }], subscribedQualities: [] },
    });
    const sent = (visible: boolean, audible: boolean) => {
      expect(picture.replaceTrack).toHaveBeenLastCalledWith(visible ? video : null);
      expect(audio.replaceTrack).toHaveBeenLastCalledWith(audible ? sound : null);
    };

    await publisher.start('text', true);
    sent(false, false);
    watch('sound', true);
    sent(false, false);
    watch('screen', true, false);
    sent(false, false);
    publisher.subscription({ kind: 'joined' });
    sent(true, true);
    publisher.shareSound(false);
    sent(true, false);
    publisher.pause(true);
    sent(false, false);
    watch('screen', false);
    publisher.pause(false);
    publisher.shareSound(true);
    sent(false, false);
    watch('screen', true);
    sent(true, true);
    publisher.subscription({ kind: 'clear' }); // The last other participant left.
    sent(false, false);
    expect(video.stop).not.toHaveBeenCalled();
    expect(sound.stop).not.toHaveBeenCalled();
  });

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
    const { pick, video, publishTrack, state } = setup();
    publishTrack.mockReturnValueOnce(new Promise(() => {}));
    const { choose } = pick();
    await vi.advanceTimersByTimeAsync(300_000);
    expect(state()).toEqual({ kind: 'choosing' });
    choose(source(video));
    await vi.advanceTimersByTimeAsync(59_000);
    expect(publishTrack).toHaveBeenCalledOnce();
    expect(state()).toMatchObject({ kind: 'starting', source: { track: video } });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(state()).toEqual({ kind: 'failed', reason: 'failed' });
    expect(video.stop).toHaveBeenCalled();
  });

  it('says nothing about a cancelled picker, and tells a computer that blocks it from a failure', async () => {
    const { pick, publishTrack, state } = setup();
    for (const [error, expected] of [
      [new DOMException('Permission denied', 'NotAllowedError'), { kind: 'idle' }],
      [new DOMException('Permission denied by system', 'NotAllowedError'), { kind: 'failed', reason: 'blocked' }],
      [new DOMException('Permission denied', 'NotAllowedError'), { kind: 'failed', reason: 'blocked' }],
      [new DOMException('Could not start video source', 'NotReadableError'), { kind: 'failed', reason: 'failed' }],
    ] as const) {
      const { done, refuse } = pick();
      refuse(error);
      await done;
      expect(state()).toEqual(expected);
    }
    expect(publishTrack).not.toHaveBeenCalled();
  });

  it('names its source, and tells a source without sound from sound that nobody asked for', async () => {
    const { publisher, pick, state } = setup();
    for (const [audio, sound, told] of [[true, noise(), 'on'], [true, undefined, 'missing'], [false, undefined, 'off']] as const) {
      const { done, choose } = pick(audio);
      choose(source(picture({ displaySurface: 'window' }), sound));
      await done;
      expect(state()).toMatchObject({ kind: 'live', source: { surface: 'window', label: 'screen:0:0', sound: told } });
      publisher.stop();
    }
  });

  it('goes on without sound when only the sound cannot be published', async () => {
    const { publisher, publishTrack, sound, state } = setup();
    const publish = publishTrack.getMockImplementation()!;
    publishTrack.mockImplementationOnce(publish).mockRejectedValueOnce(new Error('no'));
    await publisher.start('text', true);
    expect(state()).toMatchObject({ kind: 'live', source: { sound: 'missing' } });
    expect(sound.stop).toHaveBeenCalled();
  });

  it('withdraws late video publication and never sends audio after stop', async () => {
    const { publisher, video, sound, publishTrack, unpublishTrack, state } = setup();
    let finish!: () => void;
    const late = { track: video, videoTrack: video };
    publishTrack.mockImplementationOnce(() => new Promise(resolve => { finish = () => resolve(late as never); }));
    const pending = publisher.start('motion', true);
    await vi.waitFor(() => expect(publishTrack).toHaveBeenCalled());
    publisher.stop();
    expect(video.stop).toHaveBeenCalled();
    expect(sound.stop).toHaveBeenCalled();
    finish();
    await pending;
    await vi.waitFor(() => expect(unpublishTrack).toHaveBeenCalledWith(video, false));
    expect(publishTrack).toHaveBeenCalledTimes(1);
    expect(state().kind).toBe('idle');
  });

  it('pauses both tracks immediately and stops both when the captured surface ends', async () => {
    const { publisher, video, sound, unpublishTrack, state } = setup();
    await publisher.start('text', true);
    publisher.pause(true);
    expect(video.enabled).toBe(false);
    expect(sound.enabled).toBe(false);
    video.dispatchEvent(new Event('ended'));
    expect(sound.stop).toHaveBeenCalled();
    expect(state().kind).toBe('closed');
    await vi.waitFor(() => expect(unpublishTrack).toHaveBeenCalledTimes(2));
  });

  it('hides the picture before its sound, and brings it back after it', async () => {
    const { publisher, log } = setup();
    await publisher.start('text', true);
    log.length = 0;
    publisher.pause(true);
    expect(log).toEqual(['picture muted', 'sound muted']);
    publisher.pause(false);
    await vi.waitFor(() => expect(log).toHaveLength(4));
    expect(log.slice(2)).toEqual(['sound unmuted', 'picture unmuted']);
  });

  it('stays paused when it is paused again before the sound is back', async () => {
    const { publisher, publications, log } = setup();
    await publisher.start('text', true);
    publisher.pause(true);
    let finish!: () => void;
    publications[1]!.unmute.mockReturnValueOnce(new Promise(resolve => { finish = () => resolve(); }));
    publisher.pause(false);
    publisher.pause(true);
    log.length = 0;
    finish();
    await new Promise(resolve => setTimeout(resolve));
    expect(log).not.toContain('picture unmuted');
  });
});

describe('the sound of what is shared', () => {
  it('stops with the switch and comes back with it, and the browser asks nothing again', async () => {
    const { publisher, sound, getDisplayMedia, log, state } = setup();
    await publisher.start('text', true);
    expect(state()).toMatchObject({ kind: 'live', source: { sound: 'on' } });
    log.length = 0;
    publisher.shareSound(false);
    expect(sound.enabled).toBe(false);
    expect(state()).toMatchObject({ kind: 'live', source: { sound: 'off' } });
    expect(log).toEqual(['sound muted']);
    publisher.shareSound(true);
    expect(state()).toMatchObject({ kind: 'live', source: { sound: 'on' } });
    expect(log).toEqual(['sound muted', 'sound unmuted']);
    expect(sound.stop).not.toHaveBeenCalled();
    expect(getDisplayMedia).toHaveBeenCalledOnce();
  });

  it('stays held back after a pause, and is let out in one without being heard', async () => {
    const { publisher, sound, log } = setup();
    await publisher.start('text', true);
    publisher.shareSound(false);
    publisher.pause(true);
    log.length = 0;
    publisher.pause(false);
    await vi.waitFor(() => expect(log).toContain('picture unmuted'));
    expect(sound.enabled).toBe(false);
    expect(log).not.toContain('sound unmuted');
    publisher.pause(true);
    log.length = 0;
    publisher.shareSound(true);
    expect(sound.enabled).toBe(false);
    expect(log).not.toContain('sound unmuted');
    publisher.pause(false);
    await vi.waitFor(() => expect(log).toContain('sound unmuted'));
  });

  it('does not go out with a source that arrives after the switch was turned off', async () => {
    const { publisher, pick, state } = setup();
    const { done, choose } = pick(true);
    publisher.shareSound(false);
    const music = noise();
    choose(source(picture(), music));
    await done;
    expect(music.enabled).toBe(false);
    expect(state()).toMatchObject({ kind: 'live', source: { sound: 'off' } });
  });

  it.each<[string, (publisher: SharePublisher) => void, boolean]>([
    ['a pause and going on', publisher => { publisher.pause(true); publisher.pause(false); }, true],
    ['its switch turned off and on', publisher => { publisher.shareSound(false); publisher.shareSound(true); }, true],
    ['a pause', publisher => { publisher.pause(true); }, false],
    ['its switch turned off', publisher => { publisher.shareSound(false); }, false],
  ])('is right after %s while it was still being published', async (_what, change, heard) => {
    const { publisher, sound, publishTrack } = setup();
    const publish = publishTrack.getMockImplementation()!;
    let finish!: () => void;
    publishTrack.mockImplementationOnce(publish).mockImplementationOnce(async raw => {
      await new Promise<void>(resolve => { finish = resolve; });
      return publish(raw);
    });
    const sharing = publisher.start('text', true);
    await vi.waitFor(() => expect(publishTrack).toHaveBeenCalledTimes(2));
    change(publisher);
    finish();
    await sharing;
    expect(sound.enabled).toBe(heard);
  });

  it('is missing once it ended by itself, but not when the whole source did', async () => {
    vi.useFakeTimers();
    for (const [whole, expected] of [[false, { kind: 'live', source: { sound: 'missing' } }], [true, { kind: 'closed' }]] as const) {
      const { publisher, video, sound, state } = setup();
      await publisher.start('text', true);
      sound.dispatchEvent(new Event('ended'));
      expect(state()).toMatchObject({ kind: 'live', source: { sound: 'on' } });
      if (whole) {
        video.readyState = 'ended';
        video.dispatchEvent(new Event('ended'));
      }
      await vi.advanceTimersByTimeAsync(1_000);
      expect(state()).toMatchObject(expected);
      if (whole) continue;
      // Nobody misses what they switched off.
      publisher.shareSound(false);
      expect(state()).toMatchObject({ source: { sound: 'off' } });
      publisher.shareSound(true);
      expect(state()).toMatchObject({ source: { sound: 'missing' } });
    }
  });

  it('is only said to be missing until that was read, after what was said about a change', async () => {
    const { publisher, publications, pick, state } = setup();
    const first = pick(true);
    first.choose(source());
    await first.done;
    publications[0]!.track.replaceTrack.mockRejectedValueOnce(new Error('no'));
    const next = pick(true);
    next.choose(source());
    await next.done;
    expect(state()).toMatchObject({ source: { sound: 'missing' }, change: { kind: 'refused' } });
    publisher.dismiss();
    expect(state()).toMatchObject({ source: { sound: 'missing' }, change: { kind: 'none' } });
    publisher.dismiss();
    expect(state()).toMatchObject({ source: { sound: 'off' }, change: { kind: 'none' } });
    // The next source is asked for sound again.
    const last = pick(true);
    last.choose(source());
    await last.done;
    expect(state()).toMatchObject({ source: { sound: 'missing' } });
  });
});

describe('sharing something else', () => {
  it('puts the new source into the running share, so that nobody has to choose to watch again', async () => {
    const { publisher, video, sound, publishTrack, unpublishTrack, publications, pick, log, state } = setup();
    await publisher.start('text', true);
    log.length = 0;
    const { done, choose } = pick(false);
    expect(state()).toMatchObject({ kind: 'live', source: { track: video, sound: 'off' }, change: { kind: 'choosing' } });
    await vi.waitFor(() => expect(log).toEqual(['sound muted', 'picture unmuted']));
    log.length = 0;
    const next = picture({ width: 640, height: 360 });
    choose(source(next));
    await done;
    const [shown] = publications as [ReturnType<typeof setup>['publications'][number]];
    expect(shown.track.replaceTrack).toHaveBeenCalledExactlyOnceWith(next, true);
    expect(shown.track.publishOptions).toMatchObject({ screenShareSimulcastLayers: undefined });
    expect(shown.track.lastEncodedDimensions).toBeUndefined();
    expect(state()).toMatchObject({ kind: 'live', source: { track: next, sound: 'off' }, change: { kind: 'none' } });
    expect(video.stop).toHaveBeenCalled();
    expect(sound.stop).toHaveBeenCalled();
    expect(next.stop).not.toHaveBeenCalled();
    // Without sound of its own, the sound that is published falls silent beside the picture.
    expect(log).toEqual(['sound muted', 'picture unmuted']);
    expect(publishTrack).toHaveBeenCalledTimes(2);
    expect(unpublishTrack).not.toHaveBeenCalled();
  });

  it('shows a new source also when the share was paused, sound first', async () => {
    const { publisher, publications, pick, log, state } = setup();
    await publisher.start('text', true);
    publisher.pause(true);
    log.length = 0;
    const { done, choose } = pick(true);
    expect(state()).toMatchObject({ kind: 'paused', change: { kind: 'choosing' } });
    const next = picture();
    const music = noise();
    choose(source(next, music));
    await done;
    expect(state()).toMatchObject({ kind: 'live', source: { track: next, sound: 'on' } });
    expect(publications[1]!.track.replaceTrack).toHaveBeenCalledWith(music, true);
    expect(log).toEqual(['sound unmuted', 'picture unmuted']);
  });

  it('adds sound when the first source had none', async () => {
    const { publisher, publishTrack, pick } = setup();
    await publisher.start('text', false);
    const { done, choose } = pick(true);
    const music = noise();
    choose(source(picture(), music));
    await done;
    expect(publishTrack).toHaveBeenCalledTimes(2);
    expect(publishTrack).toHaveBeenLastCalledWith(music, expect.anything());
  });

  it('leaves everything as it is when the picker is cancelled', async () => {
    const { publisher, video, publications, pick, state } = setup();
    await publisher.start('text', false);
    const before = state();
    const { done, refuse } = pick();
    refuse(new DOMException('Permission denied', 'NotAllowedError'));
    await done;
    expect(state()).toEqual(before);
    expect(video.stop).not.toHaveBeenCalled();
    expect(publications[0]!.track.replaceTrack).not.toHaveBeenCalled();
  });

  it('keeps the old source when the new one cannot be shown', async () => {
    const { publisher, video, publications, unpublishTrack, pick, state } = setup();
    await publisher.start('text', false);
    publications[0]!.track.replaceTrack.mockRejectedValueOnce(new Error('no'));
    const { done, choose } = pick();
    const next = picture();
    choose(source(next));
    await done;
    expect(state()).toMatchObject({ kind: 'live', source: { track: video }, change: { kind: 'refused' } });
    expect(next.stop).toHaveBeenCalled();
    expect(video.stop).not.toHaveBeenCalled();
    expect(unpublishTrack).not.toHaveBeenCalled();
  });

  it('puts the old source back when the new one closes or takes too long', async () => {
    vi.useFakeTimers();
    for (const give of ['close', 'time out']) {
      const { publisher, video, publications, pick, state } = setup();
      await publisher.start('text', false);
      const { track } = publications[0]!;
      let finish!: () => void;
      track.replaceTrack.mockImplementationOnce((raw: unknown) => new Promise(resolve => {
        track.mediaStreamTrack = raw;
        finish = () => resolve(track);
      }));
      const { done, choose } = pick();
      const next = picture();
      choose(source(next));
      await vi.advanceTimersByTimeAsync(0);
      expect(state()).toMatchObject({ kind: 'live', source: { track: video }, change: { kind: 'taking', source: { track: next } } });
      if (give === 'close') next.dispatchEvent(new Event('ended'));
      else await vi.advanceTimersByTimeAsync(60_000);
      expect(state()).toMatchObject({ kind: 'live', source: { track: video }, change: { kind: 'refused' } });
      finish();
      await done;
      expect(track.mediaStreamTrack).toBe(video);
      expect(video.stop).not.toHaveBeenCalled();
    }
  });

  it('pauses at once while a new source takes over', async () => {
    const { publisher, publications, pick, state } = setup();
    await publisher.start('text', false);
    const { track, mute, unmute } = publications[0]!;
    let finish!: () => void;
    track.replaceTrack.mockImplementationOnce(() => new Promise(resolve => { finish = () => resolve(track); }));
    const { done, choose } = pick();
    const next = picture();
    choose(source(next));
    await vi.waitFor(() => expect(track.replaceTrack).toHaveBeenCalled());
    unmute.mockClear();
    publisher.pause(true);
    expect(next.enabled).toBe(false);
    expect(mute).toHaveBeenCalled();
    finish();
    await done;
    expect(state()).toMatchObject({ kind: 'paused', source: { track: next } });
    expect(unmute).not.toHaveBeenCalled();
  });

  it('publishes the new source when the old window closes while choosing', async () => {
    const { publisher, video, publishTrack, unpublishTrack, publications, pick, state } = setup();
    await publisher.start('text', false);
    const { track } = publications[0]!;
    const { done, choose } = pick();
    video.dispatchEvent(new Event('ended'));
    expect(video.stop).toHaveBeenCalled();
    expect(state()).toEqual({ kind: 'choosing' });
    const next = picture();
    choose(source(next));
    await done;
    expect(state().kind).toBe('live');
    expect(unpublishTrack).toHaveBeenCalledWith(track, false);
    expect(publishTrack).toHaveBeenLastCalledWith(next, expect.anything());
    expect(next.stop).not.toHaveBeenCalled();
  });

  it('starts over with the new source when the old one closes while it takes over', async () => {
    const { publisher, video, publishTrack, publications, pick, state } = setup();
    await publisher.start('text', false);
    const first = publications[0]!;
    first.track.replaceTrack.mockImplementationOnce(() => {
      // LiveKit withdraws what ended by itself.
      Object.assign(first, { track: undefined, videoTrack: undefined });
      video.dispatchEvent(new Event('ended'));
      return Promise.reject(new Error('unpublished'));
    });
    const { done, choose } = pick();
    const next = picture();
    choose(source(next));
    await done;
    expect(state()).toMatchObject({ kind: 'live', source: { track: next } });
    expect(publishTrack).toHaveBeenLastCalledWith(next, expect.anything());
    expect(next.stop).not.toHaveBeenCalled();
  });
});

describe('the layers of a shared screen', () => {
  const published = async (fake: ReturnType<typeof setup>, profile: 'text' | 'motion'): Promise<Fake> => {
    await fake.publisher.start(profile, false);
    return fake.video;
  };

  it('preserves HD glyph detail on the low rate text layer', async () => {
    const fake = setup();
    const video = await published(fake, 'text');
    expect(video.contentHint).toBe('motion');
    expect(fake.publishTrack).toHaveBeenCalledWith(video, expect.objectContaining({
      screenShareEncoding: { priority: 'low', maxBitrate: 4_000_000, maxFramerate: 30 },
      screenShareSimulcastLayers: [expect.objectContaining({
        width: 1920, height: 1080,
        encoding: { maxFramerate: 5, maxBitrate: 225_000, priority: 'low' },
      })],
      degradationPreference: 'maintain-resolution',
    }));
  });

  it.each([[1920, 1080], [720, 1280]])('bounds Motion fallback for %ix%i without capping the high layer', async (width, height) => {
    const fake = setup(width, height);
    const video = await published(fake, 'motion');
    expect(video.contentHint).toBe('motion');
    expect(fake.publishTrack).toHaveBeenCalledWith(video, expect.objectContaining({
      screenShareEncoding: { priority: 'low', maxBitrate: 6_000_000, maxFramerate: 60 },
      screenShareSimulcastLayers: [expect.objectContaining({
        width: width / 2, height: height / 2,
        encoding: { maxFramerate: 24, maxBitrate: 200_000, priority: 'low' },
      })],
      degradationPreference: 'maintain-framerate',
    }));
  });

  it.each([
    ['motion', 640, 360], ['text', 640, 360],
  ] as const)('announces %s at %ix%i on older servers without sending a first frame', async (profile, width, height) => {
    const fake = setup(width, height);
    const video = await published(fake, profile);
    expect(video.contentHint).toBe(profile);
    expect(fake.publishTrack).toHaveBeenCalledWith(video, expect.objectContaining({
      simulcast: false, screenShareSimulcastLayers: undefined,
    }));
  });
});
