import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Track, type RemoteTrack } from 'livekit-client';
import { VoicePlayback } from './voice-playback';

class Sink {
  static instances: Sink[] = [];
  static play = vi.fn<() => Promise<void>>();
  static route = vi.fn<(id: string) => Promise<void>>();
  srcObject: unknown;
  paused = false;
  onpause?: (() => void) | null;
  muted = false;
  volume = 1;
  play = Sink.play;
  pause = vi.fn();
  setSinkId = Sink.route;
  constructor() { Sink.instances.push(this); }
}

const mic = { kind: Track.Kind.Audio, source: Track.Source.Microphone } as RemoteTrack;
let playback: VoicePlayback;

beforeEach(() => {
  Sink.instances = [];
  Sink.play.mockReset().mockResolvedValue();
  Sink.route.mockReset().mockResolvedValue();
  vi.stubGlobal('Audio', Sink);
  vi.stubGlobal('MediaStream', class {});
  playback = new VoicePlayback(() => playback.sync(false));
});
afterEach(() => vi.unstubAllGlobals());

describe('voice playback', () => {
  it('invalidates only the paused sink and isolates a replacement from old pause events', () => {
    const other = { ...mic } as RemoteTrack;
    playback.attach(mic, 'alice');
    playback.attach(other, 'bob');
    const before = playback.audiblePeriod(mic);
    const continuous = playback.audiblePeriod(other);
    const pause = Sink.instances[0]!.onpause!;
    pause();
    expect(playback.audiblePeriod(mic)).not.toBe(before);
    expect(playback.audiblePeriod(other)).toBe(continuous);
    playback.detach(mic);
    playback.attach(mic, 'alice');
    const replacement = playback.audiblePeriod(mic);
    pause();
    expect(playback.audiblePeriod(mic)).toBe(replacement);
  });

  it('prioritizes only microphones playing through the local mix', () => {
    playback.attach(mic, 'alice');
    const initial = playback.audiblePeriod(mic);
    expect(initial).toBeDefined();
    playback.update('alice', { locallyMuted: true }, false);
    expect(playback.audiblePeriod(mic)).toBeUndefined();
    playback.update('alice', { locallyMuted: false, volume: 0 }, false);
    expect(playback.audiblePeriod(mic)).toBeUndefined();
    playback.update('alice', { volume: 100 }, true);
    expect(playback.audiblePeriod(mic)).toBeUndefined();
    playback.sync(false);
    expect(playback.audiblePeriod(mic)).toBeDefined();
    expect(playback.audiblePeriod(mic)).not.toBe(initial);
    Sink.instances[0]!.paused = true;
    expect(playback.audiblePeriod(mic)).toBeUndefined();
    playback.detach(mic);
    expect(playback.audiblePeriod(mic)).toBeUndefined();
  });

  it('holds new tracks and discards late routes during speaker loss, preserving local mute', async () => {
    let finish!: () => void;
    Sink.route.mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
    playback.selectOutput('usb');
    playback.attach(mic, 'first');
    playback.selectOutput('usb', []);
    playback.attach({ ...mic } as RemoteTrack, 'second');
    playback.update('second', { locallyMuted: true }, false);
    playback.resume();
    playback.resumePaused();
    finish();
    await Promise.resolve();
    expect(Sink.instances.every(el => el.muted && !el.srcObject)).toBe(true);
    expect(Sink.play).not.toHaveBeenCalled();
    const devices = [{ kind: 'audiooutput', deviceId: 'usb' } as MediaDeviceInfo];
    playback.selectOutput('usb', devices);
    await Promise.resolve();
    playback.selectOutput('usb', devices);
    expect(Sink.play).toHaveBeenCalledTimes(2);
    expect(Sink.instances.slice(-2).map(el => el.muted)).toEqual([false, true]);
    playback.selectOutput('usb', []);
    playback.selectOutput('');
    expect(Sink.play).toHaveBeenCalledTimes(4);
    expect(Sink.instances.slice(-2).map(el => el.muted)).toEqual([false, true]);
  });

  it('retries only the blocked peer without muting or rerouting healthy speech', async () => {
    playback.selectOutput('headset');
    playback.attach(mic, 'healthy');
    await Promise.resolve();
    Sink.play.mockRejectedValueOnce(Error('gesture required'));
    playback.attach({ ...mic } as RemoteTrack, 'blocked');
    await Promise.resolve();
    await Promise.resolve();
    expect(playback.blocked).toBe(true);
    playback.resume();
    expect(Sink.instances[0]!.muted).toBe(false);
    expect(Sink.route).toHaveBeenCalledTimes(3);
    await Promise.resolve();
    expect(Sink.play).toHaveBeenCalledTimes(3);
    expect(playback.blocked).toBe(false);
  });

  it('does not offer a retry or restart routing while a device switch is pending', async () => {
    let finish!: () => void;
    Sink.route.mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
    playback.selectOutput('headset');
    playback.attach(mic, 'peer');
    expect(playback.blocked).toBe(false);
    playback.resume();
    expect(Sink.route).toHaveBeenCalledOnce();
    finish();
    await Promise.resolve();
    expect(Sink.play).toHaveBeenCalledOnce();
  });

  it('resumes interrupted audio once and leaves blocked playback for a user gesture', async () => {
    playback.attach(mic, 'peer');
    playback.resumePaused();
    expect(Sink.play).toHaveBeenCalledOnce();
    await Promise.resolve();
    Sink.instances[0]!.paused = true;
    Sink.play.mockRejectedValueOnce(Error('gesture required'));
    playback.resumePaused();
    await Promise.resolve();
    expect(playback.blocked).toBe(true);
    playback.resumePaused();
    expect(Sink.play).toHaveBeenCalledTimes(2);
    playback.resume();
    expect(Sink.play).toHaveBeenCalledTimes(3);
  });

  it('bounds inactive settings without ever evicting a playing muted peer', () => {
    playback.attach(mic, 'playing');
    playback.update('playing', { locallyMuted: true }, false);
    for (let i = 0; i < 64; i++) playback.update(String(i), { volume: 1 }, false);
    expect(playback.settings('0').volume).toBe(100);
    expect(playback.settings('1').volume).toBe(1);
    expect(playback.settings('playing').locallyMuted).toBe(true);
    expect(Sink.instances[0]!.muted).toBe(true);
  });

  it('silences on mute and deafen, restores volume, detaches immediately', () => {
    playback.attach(mic, 'peer');
    const audio = Sink.instances[0]!;
    playback.update('peer', { volume: 30, locallyMuted: true }, false);
    expect(audio.muted).toBe(true);
    playback.update('peer', { locallyMuted: false }, true);
    expect(audio.muted).toBe(true);
    playback.sync(false);
    expect(audio.muted).toBe(false);
    expect(audio.volume).toBe(0.3);
    playback.clear();
    expect(audio.srcObject).toBeNull();
    expect(audio.muted).toBe(true);
    expect(audio.pause).toHaveBeenCalledOnce();
  });

  it('never plays on a stale output or after a rejected output switch', async () => {
    let finish = () => {};
    Sink.route.mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }))
      .mockRejectedValueOnce(Error('unavailable'));
    playback.selectOutput('headset');
    playback.attach(mic, 'peer');
    playback.selectOutput('monitor');
    finish();
    await Promise.resolve();
    expect(Sink.play).not.toHaveBeenCalled();
    expect(playback.blocked).toBe(true);
    expect(Sink.instances.every((audio) => audio.muted)).toBe(true);
    playback.selectOutput('');
    expect(Sink.play).toHaveBeenCalledOnce();
    expect(playback.blocked).toBe(false);
  });

  it('supports explicit retry after rejected autoplay and ignores non-mic tracks', async () => {
    playback.attach({ ...mic, source: Track.Source.ScreenShareAudio } as RemoteTrack, 'peer');
    expect(Sink.instances).toHaveLength(0);
    Sink.play.mockRejectedValueOnce(Error('blocked'));
    playback.attach(mic, 'peer');
    await Promise.resolve();
    expect(playback.blocked).toBe(true);
    playback.resume();
    expect(playback.blocked).toBe(false);
    expect(Sink.play).toHaveBeenCalledTimes(2);
  });
});
