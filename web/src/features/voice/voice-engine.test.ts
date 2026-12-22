import { ClientConfigSetting } from '@livekit/protocol';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { RoomEvent, Track } from 'livekit-client';
import type * as LiveKit from 'livekit-client';
import { VoiceEngine, VoicePreferences } from './voice-engine';

const sdk = vi.hoisted(() => ({
  publisher: { setConfiguration: vi.fn(), getStats: vi.fn(), getConnectionState: () => 'connected' },
  subscriber: { setConfiguration: vi.fn(), getStats: vi.fn(),
    getConnectionState: vi.fn<() => RTCPeerConnectionState>(() => 'connected') },
  transport: { rtcConfig: newConfig(), latestJoinResponse: { clientConfiguration: { forceRelay: 0 } } },
  connect: vi.fn<() => Promise<void>>(),
  disconnect: vi.fn<() => Promise<void>>(),
  publishTrack: vi.fn<() => Promise<unknown>>(),
  mute: vi.fn(), unmute: vi.fn(), replaceTrack: vi.fn(),
  unpublishTrack: vi.fn<() => Promise<void>>(),
  events: new Map<string, (...args: unknown[]) => void>(),
  peers: new Map<string, { identity: string; name?: string; isMicrophoneEnabled: boolean;
    isSpeaking: boolean; trackPublications: Map<string, unknown> }>(),
}));

function newConfig(): RTCConfiguration {
  return { iceTransportPolicy: 'relay' };
}
vi.mock('livekit-client', async (importOriginal) => ({
  ...await importOriginal<typeof LiveKit>(),
  Room: class {
    engine = Object.assign(sdk.transport, { pcManager: { publisher: sdk.publisher, subscriber: sdk.subscriber } });
    connect = sdk.connect;
    disconnect = sdk.disconnect;
    localParticipant = { ...sdk, identity: 'me' };
    remoteParticipants = sdk.peers;
    on(name: string, listener: (...args: unknown[]) => void) {
      sdk.events.set(name, listener);
      return this;
    }
  },
}));

function microphone() {
  const track = Object.assign(new EventTarget(), { enabled: true, stop: vi.fn() });
  const stream = { getAudioTracks: () => [track], getTracks: () => [track] };
  return { stream, track };
}
const capture = vi.fn<() => Promise<ReturnType<typeof microphone>['stream']>>();
let engine: VoiceEngine;
beforeEach(() => {
  vi.resetAllMocks();
  sdk.transport.rtcConfig = newConfig();
  vi.useFakeTimers();
  sdk.connect.mockResolvedValue();
  sdk.disconnect.mockResolvedValue();
  sdk.publishTrack.mockResolvedValue({ mute: sdk.mute, unmute: sdk.unmute, audioTrack: { replaceTrack: sdk.replaceTrack } });
  sdk.unpublishTrack.mockResolvedValue();
  sdk.peers.clear();
  sdk.peers.set('peer', {
    identity: 'peer', isMicrophoneEnabled: true, isSpeaking: true, trackPublications: new Map(),
  });
  vi.stubGlobal('navigator', {
    mediaDevices: Object.assign(new EventTarget(), {
      getUserMedia: capture, enumerateDevices: () => Promise.resolve([]),
    }),
  });
  engine = new VoiceEngine(() => {});
});
afterEach(async () => {
  await engine.leave();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe('voice engine', () => {
  it.each(['mute', 'deafen', 'zero volume', 'remote mute', 'reattach', 'positive gain'])(
    'uses only continuous microphone playback to limit screens across %s', async change => {
      vi.stubGlobal('Audio', class { paused = false; async play() {} pause() {} });
      vi.stubGlobal('MediaStream', class {});
      const peer = sdk.peers.get('peer')!;
      const track = { source: Track.Source.Microphone, kind: Track.Kind.Audio, mediaStreamTrack: { id: 'mic' } };
      const mic = { ...track, track, isMuted: false, isEnabled: true, setEnabled: vi.fn(), setSubscribed: vi.fn() };
      peer.trackPublications.set('mic', mic);
      peer.trackPublications.set('video', {
        source: Track.Source.ScreenShare, kind: Track.Kind.Video, trackSid: 'video',
        setVideoQuality: vi.fn(), setSubscribed: vi.fn(),
      });
      const report = (n: number) => new Map([['mic', {
        type: 'inbound-rtp', trackIdentifier: 'mic', ssrc: 1, timestamp: n * 2000,
        packetsReceived: n * 90, packetsLost: n * 10, bytesReceived: n * 1000,
      }]]);
      await engine.join('wss://voice', 'ticket');
      const attach = () => sdk.events.get(RoomEvent.TrackSubscribed)?.(track, mic, peer);
      attach();
      engine.watch('video', true);
      sdk.subscriber.getStats.mockResolvedValueOnce(report(1));
      await vi.advanceTimersByTimeAsync(5000);
      let resolve!: (value: ReturnType<typeof report>) => void;
      sdk.subscriber.getStats.mockImplementationOnce(() => new Promise(done => { resolve = done; }));
      await vi.advanceTimersByTimeAsync(2000);
      switch (change) {
        case 'mute': engine.localMute('peer', true); engine.localMute('peer', false); break;
        case 'deafen': engine.deafen(true); engine.deafen(false); break;
        case 'zero volume': engine.volume('peer', 0); engine.volume('peer', 45); break;
        case 'remote mute':
          mic.isMuted = true;
          sdk.events.get(RoomEvent.TrackMuted)?.(mic, peer);
          mic.isMuted = false;
          sdk.events.get(RoomEvent.TrackUnmuted)?.(mic, peer);
          break;
        case 'reattach': sdk.events.get(RoomEvent.TrackUnsubscribed)?.(track); attach(); break;
        case 'positive gain': engine.volume('peer', 45); break;
      }
      resolve(report(2));
      await vi.advanceTimersByTimeAsync(0);
      const quality = () => engine.snapshot.screens[0]?.quality.kind;
      expect(quality()).toBe(change === 'positive gain' ? 'limited' : 'auto');
      sdk.subscriber.getStats.mockResolvedValueOnce(report(3)).mockResolvedValueOnce(report(4));
      await vi.advanceTimersByTimeAsync(2000);
      expect(quality()).toBe(change === 'positive gain' ? 'limited' : 'auto');
      await vi.advanceTimersByTimeAsync(2000);
      expect(quality()).toBe('limited');
    },
  );

  const ice = (username: string) => ({
    expiresAt: '2030-01-01T00:00:00Z',
    iceServers: [{ urls: ['turn:relay.test:3478?transport=udp'], username, credential: 'fixture' }],
  });

  it('supplies initial ICE settings and rotates existing transports without restarting voice', async () => {
    expect(engine.refreshIce(ice('unused'))).toBe(false);
    await engine.join('wss://voice', 'ticket', ice('initial'));
    expect(sdk.connect).toHaveBeenCalledWith('wss://voice', 'ticket', expect.objectContaining({
      rtcConfig: { iceServers: ice('initial').iceServers },
    }));
    expect(engine.refreshIce(ice('renewed'))).toBe(true);
    const expected = { iceTransportPolicy: 'relay', iceServers: ice('renewed').iceServers };
    expect(sdk.transport.rtcConfig).toEqual(expected);
    expect(sdk.publisher.setConfiguration).toHaveBeenCalledWith(expected);
    expect(sdk.subscriber.setConfiguration).toHaveBeenCalledWith(expected);
    expect(sdk.connect).toHaveBeenCalledOnce();
    expect(sdk.disconnect).not.toHaveBeenCalled();
    expect(capture).not.toHaveBeenCalled();
    await engine.leave();
    expect(engine.refreshIce(ice('stale'))).toBe(false);
    expect(sdk.publisher.setConfiguration).toHaveBeenCalledOnce();
  });

  it('retains server-enforced relay on renewal even when absent from the initial user config', async () => {
    await engine.join('wss://voice', 'ticket', ice('initial'));
    sdk.transport.rtcConfig = {};
    sdk.transport.latestJoinResponse.clientConfiguration.forceRelay = ClientConfigSetting.ENABLED;
    try {
      expect(engine.refreshIce(ice('new'))).toBe(true);
      const relay = { iceTransportPolicy: 'relay', iceServers: ice('new').iceServers };
      expect(sdk.publisher.setConfiguration).toHaveBeenCalledWith(relay);
      expect(sdk.subscriber.setConfiguration).toHaveBeenCalledWith(relay);
    } finally {
      sdk.transport.latestJoinResponse.clientConfiguration.forceRelay = 0;
      sdk.transport.rtcConfig = newConfig();
    }
  });

  it('reports partial ICE rejection without skipping the other transport or ending the call', async () => {
    await engine.join('wss://voice', 'ticket');
    sdk.publisher.setConfiguration.mockImplementationOnce(() => { throw new Error('rejected'); });
    expect(engine.refreshIce(ice('renewed'))).toBe(false);
    expect(sdk.subscriber.setConfiguration).toHaveBeenCalledWith(sdk.transport.rtcConfig);
    expect(sdk.transport.rtcConfig.iceServers).toEqual(ice('renewed').iceServers);
    expect(engine.snapshot.kind).toBe('connected');
    expect(engine.refreshIce(ice('retry'))).toBe(true);
    expect(sdk.publisher.setConfiguration).toHaveBeenCalledTimes(2);
  });

  it('restores saved routing and controls before the first incoming track can play', async () => {
    const preferences = new VoicePreferences();
    const route = vi.fn<() => Promise<void>>().mockResolvedValue();
    const played: boolean[] = [];
    class Sink {
      muted = false;
      setSinkId = route;
      play() { played.push(this.muted); return Promise.resolve(); }
      pause() {}
    }
    vi.stubGlobal('HTMLAudioElement', class { setSinkId() {} });
    vi.stubGlobal('Audio', Sink);
    vi.stubGlobal('MediaStream', class {});
    engine = new VoiceEngine(() => {}, preferences);
    await engine.join('wss://voice', 'first');
    engine.selectOutput('headset');
    engine.selectInput('usb');
    engine.setProcessing({ ...engine.snapshot.processing, noiseSuppression: false });
    engine.localMute('peer', true);
    engine.volume('peer', 20);
    engine.pushToTalk(true);
    engine.deafen(true);
    const peer = sdk.peers.get('peer')!;
    sdk.peers.clear();
    sdk.events.get(RoomEvent.SignalReconnecting)?.();
    await engine.leave();
    engine = new VoiceEngine(() => {}, preferences);
    const joining = engine.join('wss://voice', 'second');
    const mic = { kind: Track.Kind.Audio, source: Track.Source.Microphone };
    const publication = { ...mic, isEnabled: true, setEnabled: vi.fn() };
    sdk.events.get(RoomEvent.TrackSubscribed)?.(mic, publication, { identity: 'other', name: 'peer' });
    expect(publication.setEnabled).toHaveBeenCalledExactlyOnceWith(false);
    await joining;
    expect(route).toHaveBeenCalledWith('headset');
    expect(played).toEqual([true]);
    expect(engine.snapshot).toMatchObject({ kind: 'connected', input: 'usb', output: 'headset',
      pushToTalk: true, muted: true, deafened: true, processing: { noiseSuppression: false } });
    sdk.peers.set('peer', peer);
    expect(engine.snapshot.participants[1]).toMatchObject({ locallyMuted: true, volume: 20 });
    engine.deafen(false);
    expect(capture).not.toHaveBeenCalled();
  });

  it('does not restore a held microphone or share controls with another account', async () => {
    const preferences = new VoicePreferences();
    engine = new VoiceEngine(() => {}, preferences);
    capture.mockResolvedValue(microphone().stream);
    await engine.join('wss://voice', 'first');
    engine.pushToTalk(true);
    engine.keyDown();
    await vi.advanceTimersByTimeAsync(0);
    expect(engine.snapshot.muted).toBe(false);
    await engine.leave();
    engine = new VoiceEngine(() => {}, preferences);
    await engine.join('wss://voice', 'second');
    expect(engine.snapshot).toMatchObject({ muted: true, requesting: false, pushToTalk: true });
    expect(capture).toHaveBeenCalledOnce();
    await engine.leave();
    engine = new VoiceEngine(() => {});
    await engine.join('wss://voice', 'another');
    expect(engine.snapshot.pushToTalk).toBe(false);
  });

  it('listens without requesting permission, including after a denial', async () => {
    await engine.join('wss://voice', 'private');
    expect(sdk.connect).toHaveBeenCalledWith('wss://voice', 'private', { autoSubscribe: false, maxRetries: 0 });
    expect(engine.snapshot).toMatchObject({ kind: 'connected', muted: true });
    expect(capture).not.toHaveBeenCalled();
    capture.mockRejectedValue(Error('private'));
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(engine.snapshot).toMatchObject({ kind: 'connected', muted: true, requesting: false });
    expect(engine.snapshot.error).not.toContain('private');
    expect(sdk.publishTrack).not.toHaveBeenCalled();
  });

  it.each(['blur', 'pointercancel'])('drops late PTT permission after %s', async (event) => {
    const { track, stream } = microphone();
    capture.mockResolvedValue(stream);
    await engine.join('wss://voice', 'private');
    engine.pushToTalk(true);
    engine.keyDown();
    expect(engine.snapshot.requesting).toBe(true);
    window.dispatchEvent(new Event(event));
    await vi.advanceTimersByTimeAsync(0);
    expect(track.stop).toHaveBeenCalled();
    expect(sdk.publishTrack).not.toHaveBeenCalled();
  });

  it('shows temporary media loss and honors a mute before the same transport recovers', async () => {
    const { track, stream } = microphone();
    capture.mockResolvedValue(stream);
    await engine.join('wss://voice', 'ticket');
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    sdk.subscriber.getConnectionState.mockReturnValueOnce('disconnected');
    await vi.advanceTimersByTimeAsync(5000);
    expect(engine.snapshot).toMatchObject({ kind: 'connected', path: 'interrupted', muted: false });
    engine.mute(true);
    expect(track.stop).toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(5000);
    expect(engine.snapshot).toMatchObject({ kind: 'connected', path: 'unknown', muted: true });
    expect(sdk.connect).toHaveBeenCalledOnce();
    expect(capture).toHaveBeenCalledOnce();
  });

  it('stops a live mic synchronously and never adopts stale disconnect events', async () => {
    const { track, stream } = microphone();
    capture.mockResolvedValue(stream);
    await engine.join('wss://voice', 'private');
    const stale = sdk.events.get(RoomEvent.Disconnected);
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(engine.snapshot.muted).toBe(false);
    expect(sdk.publishTrack).toHaveBeenCalledWith(track, expect.objectContaining({ source: Track.Source.Microphone }));
    sdk.events.get(RoomEvent.Reconnecting)?.();
    expect(track.enabled).toBe(false);
    expect(track.stop).toHaveBeenCalled();
    expect(engine.snapshot.kind).toBe('failed');
    await engine.join('wss://voice', 'new');
    stale?.();
    expect(engine.snapshot).toMatchObject({ kind: 'connected', muted: true });
  });

  it('bounds join and disconnect and handles cancellation before connect returns', async () => {
    sdk.connect.mockReturnValue(new Promise(() => {}));
    sdk.disconnect.mockReturnValue(new Promise(() => {}));
    const joining = engine.join('wss://voice', 'private');
    await vi.advanceTimersByTimeAsync(20_000);
    await joining;
    expect(engine.snapshot.kind).toBe('failed');
    const retry = engine.join('wss://voice', 'private');
    const leave = engine.leave();
    await vi.advanceTimersByTimeAsync(2_000);
    await Promise.all([retry, leave]);
    expect(engine.snapshot.kind).toBe('idle');
  });

  it('reuses one publication with fresh capture and rejects a late replacement after release', async () => {
    const first = microphone();
    const second = microphone();
    const third = microphone();
    capture.mockResolvedValueOnce(first.stream).mockResolvedValueOnce(second.stream).mockResolvedValueOnce(third.stream);
    await engine.join('wss://voice', 'private');
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    engine.mute(true);
    expect(first.track.stop).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(0);
    expect(sdk.mute).toHaveBeenCalledOnce();
    let finish!: () => void;
    sdk.replaceTrack.mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(sdk.replaceTrack).toHaveBeenCalledWith(second.track, true);
    engine.mute(true);
    expect(second.track.stop).toHaveBeenCalledOnce();
    finish();
    await vi.advanceTimersByTimeAsync(0);
    expect(sdk.unmute).not.toHaveBeenCalled();
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(sdk.publishTrack).toHaveBeenCalledOnce();
    expect(sdk.replaceTrack).toHaveBeenLastCalledWith(third.track, true);
    expect(sdk.unmute).toHaveBeenCalledOnce();
    expect(engine.snapshot.muted).toBe(false);
  });

  it('ignores a device scan started before selecting another microphone', async () => {
    let finish!: () => void;
    const pending = new Promise<MediaDeviceInfo[]>(resolve => { finish = () => resolve([]); });
    const scan = vi.spyOn(navigator.mediaDevices, 'enumerateDevices')
      .mockReturnValueOnce(pending)
      .mockResolvedValue([{ kind: 'audioinput', deviceId: 'usb' } as MediaDeviceInfo]);
    await engine.join('wss://voice', 'private');
    expect(scan).toHaveBeenCalledOnce();
    engine.selectInput('usb');
    capture.mockReturnValueOnce(new Promise(() => {}));
    engine.mute(false);
    finish();
    await vi.advanceTimersByTimeAsync(0);
    expect(engine.snapshot).toMatchObject({ requesting: true, input: 'usb', error: undefined });
  });

  it('stops a missing microphone even when a speaker has the same device ID', async () => {
    const { stream, track } = microphone();
    capture.mockResolvedValueOnce(stream);
    const scan = vi.spyOn(navigator.mediaDevices, 'enumerateDevices')
      .mockResolvedValue([{ kind: 'audioinput', deviceId: 'default' } as MediaDeviceInfo]);
    await engine.join('wss://voice', 'private');
    engine.selectInput('default');
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(engine.snapshot.muted).toBe(false);
    scan.mockResolvedValue([{ kind: 'audiooutput', deviceId: 'default' } as MediaDeviceInfo]);
    navigator.mediaDevices.dispatchEvent(new Event('devicechange'));
    await vi.advanceTimersByTimeAsync(0);
    expect(track.stop).toHaveBeenCalledOnce();
    expect(engine.snapshot.muted).toBe(true);
    expect(engine.snapshot.error).toMatch(/microphone unavailable/u);
    // Plugging it back in withdraws the warning but never reopens it, even
    // after an unmute without it failed for a reason of its own.
    capture.mockRejectedValueOnce(new Error('Missing device'));
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(engine.snapshot.error).toMatch(/Check permissions/u);
    scan.mockResolvedValue([{ kind: 'audioinput', deviceId: 'default' } as MediaDeviceInfo]);
    navigator.mediaDevices.dispatchEvent(new Event('devicechange'));
    await vi.advanceTimersByTimeAsync(0);
    expect(engine.snapshot).toMatchObject({ error: undefined, muted: true });
    scan.mockResolvedValue([]);
    navigator.mediaDevices.dispatchEvent(new Event('devicechange'));
    await vi.advanceTimersByTimeAsync(0);
    expect(engine.snapshot.error).toMatch(/microphone unavailable/u);
    // Still missing after changes that do not replace it.
    engine.setProcessing({ echoCancellation: false, noiseSuppression: true, autoGainControl: true });
    engine.deafen(true);
    engine.deafen(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(engine.snapshot.error).toMatch(/microphone unavailable/u);
    engine.selectInput('');
    expect(engine.snapshot.error).toBeUndefined();
    expect(capture).toHaveBeenCalledTimes(2);
  });

  it('keeps a capture failure when permission only reveals the existing inputs', async () => {
    capture.mockRejectedValueOnce(new Error('Device in use'));
    const scan = vi.spyOn(navigator.mediaDevices, 'enumerateDevices')
      .mockResolvedValue([{ kind: 'audioinput', deviceId: '' } as MediaDeviceInfo]);
    await engine.join('wss://voice', 'private');
    await vi.advanceTimersByTimeAsync(0);
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    scan.mockResolvedValue([{ kind: 'audioinput', deviceId: 'usb' } as MediaDeviceInfo]);
    navigator.mediaDevices.dispatchEvent(new Event('devicechange'));
    await vi.advanceTimersByTimeAsync(0);
    expect(engine.snapshot.inputs).toHaveLength(1);
    expect(engine.snapshot.error).toMatch(/Check permissions/u);
  });

  it('withdraws the disconnected warning when a system default microphone returns', async () => {
    const { stream, track } = microphone();
    capture.mockResolvedValueOnce(stream);
    const usb = { kind: 'audioinput', deviceId: 'usb' } as MediaDeviceInfo;
    const scan = vi.spyOn(navigator.mediaDevices, 'enumerateDevices').mockResolvedValue([usb]);
    await engine.join('wss://voice', 'private');
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    track.dispatchEvent(new Event('ended'));
    const rescan = async (devices: MediaDeviceInfo[]) => {
      scan.mockResolvedValue(devices);
      navigator.mediaDevices.dispatchEvent(new Event('devicechange'));
      await vi.advanceTimersByTimeAsync(0);
    };
    await rescan([]);
    expect(engine.snapshot.error).toMatch(/Microphone disconnected/u);
    await rescan([usb]);
    expect(engine.snapshot).toMatchObject({ error: undefined, muted: true });
    expect(capture).toHaveBeenCalledOnce();
  });

  it('closes the previous input before switching and requires fresh consent on device loss', async () => {
    const first = microphone();
    const second = microphone();
    capture.mockResolvedValueOnce(first.stream).mockResolvedValueOnce(second.stream);
    await engine.join('wss://voice', 'private');
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    engine.selectInput('other');
    expect(first.track.stop).toHaveBeenCalledOnce();
    expect(engine.snapshot.muted).toBe(true);
    expect(capture).toHaveBeenCalledOnce();
    engine.selectInput('');
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    first.track.dispatchEvent(new Event('ended'));
    expect(engine.snapshot.muted).toBe(false);
    second.track.dispatchEvent(new Event('ended'));
    expect(engine.snapshot.muted).toBe(true);
    expect(second.track.stop).toHaveBeenCalledOnce();
    expect(capture).toHaveBeenCalledTimes(2);
  });

  it('discards a microphone granted after the prompt timed out', async () => {
    const { track, stream } = microphone();
    let grant = () => {};
    capture.mockReturnValue(new Promise((resolve) => { grant = () => resolve(stream); }));
    await engine.join('wss://voice', 'private');
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(engine.snapshot.requesting).toBe(false);
    grant();
    await vi.advanceTimersByTimeAsync(0);
    expect(track.stop).toHaveBeenCalledOnce();
    expect(sdk.publishTrack).not.toHaveBeenCalled();
  });

  it('applies processing on explicit capture only and cancels pending and live mics on change', async () => {
    const first = microphone();
    const second = microphone();
    capture.mockResolvedValueOnce(first.stream).mockResolvedValueOnce(second.stream);
    await engine.join('wss://voice', 'private');
    const defaults = { echoCancellation: true, noiseSuppression: true, autoGainControl: true };
    expect(engine.snapshot.processing).toEqual(defaults);
    engine.setProcessing({ ...defaults, echoCancellation: false });
    expect(capture).not.toHaveBeenCalled();
    engine.mute(false);
    const off = { echoCancellation: false, noiseSuppression: false, autoGainControl: false };
    engine.setProcessing(off);
    await vi.advanceTimersByTimeAsync(0);
    expect(first.track.stop).toHaveBeenCalledOnce();
    expect(sdk.publishTrack).not.toHaveBeenCalled();
    engine.mute(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(capture).toHaveBeenLastCalledWith({
      audio: { ...off, channelCount: 1, deviceId: undefined }, video: false,
    });
    engine.setProcessing(off);
    expect(engine.snapshot.muted).toBe(false);
    engine.setProcessing(defaults);
    expect(second.track.stop).toHaveBeenCalledOnce();
    expect(engine.snapshot.muted).toBe(true);
    expect(capture).toHaveBeenCalledTimes(2);
  });

  it('preserves individual volume across local mute and deafen', async () => {
    await engine.join('wss://voice', 'private');
    engine.volume('peer', 42);
    engine.localMute('peer', true);
    engine.deafen(true);
    expect(engine.snapshot.participants[1]).toMatchObject({ volume: 42, locallyMuted: true, speaking: true });
    engine.localMute('peer', false);
    engine.deafen(false);
    expect(engine.snapshot.participants[1]).toMatchObject({ volume: 42, locallyMuted: false });
  });

  it('resumes only the microphone when both local mute and zero volume clear', async () => {
    await engine.join('wss://voice', 'private');
    const tracks = sdk.peers.get('peer')!.trackPublications;
    const mic = {
      kind: Track.Kind.Audio, source: Track.Source.Microphone, track: {}, isEnabled: true,
      setEnabled: vi.fn((enabled: boolean) => { mic.isEnabled = enabled; }),
    };
    const sound = { ...mic, source: Track.Source.ScreenShareAudio, setEnabled: vi.fn() };
    tracks.set('mic', mic);
    tracks.set('sound', sound);
    engine.volume('peer', 0);
    engine.localMute('peer', true);
    engine.volume('peer', 35);
    expect(mic.setEnabled).toHaveBeenCalledExactlyOnceWith(false);
    engine.localMute('peer', false);
    engine.localMute('peer', true);
    engine.volume('peer', 0);
    engine.localMute('peer', false);
    expect(mic.isEnabled).toBe(false);
    engine.volume('peer', 20);
    expect(mic.setEnabled.mock.calls).toEqual([[false], [true], [false], [true]]);
    expect(sound.setEnabled).not.toHaveBeenCalled();
  });

  it('only subscribes to audio tagged as microphone', async () => {
    await engine.join('wss://voice', 'private');
    const setSubscribed = vi.fn();
    for (const source of [Track.Source.ScreenShareAudio, Track.Source.Unknown, Track.Source.Microphone]) {
      sdk.events.get(RoomEvent.TrackPublished)?.({ kind: Track.Kind.Audio, source, setSubscribed });
    }
    expect(setSubscribed).toHaveBeenCalledExactlyOnceWith(true);
  });

  it('retains mute and volume across remote rejoin with a fresh grant UUID', async () => {
    const peer = sdk.peers.get('peer')!;
    peer.name = 'account-code';
    await engine.join('wss://voice', 'private');
    engine.volume('peer', 15);
    engine.localMute('peer', true);
    sdk.peers.delete('peer');
    sdk.peers.set('new-id', { ...peer, identity: 'new-id' });
    engine.localMute('peer', false);
    expect(engine.snapshot.participants[1]).toMatchObject({
      identity: 'new-id', locallyMuted: true, volume: 15,
    });
    engine.localMute('new-id', false);
    expect(engine.snapshot.participants[1]).toMatchObject({ locallyMuted: false, volume: 15 });
  });
});
