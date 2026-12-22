import { ClientConfigSetting } from '@livekit/protocol';
import {
  LogLevel, Room, RoomEvent, Track, isRemoteTrack, setLogLevel,
  type LocalTrackPublication, type Participant, type RemoteParticipant, type RemoteTrackPublication,
} from 'livekit-client';
import type { IceConfiguration } from '@/generated/protocol';
import { toRtcIceServers } from '@/lib/webrtc/ice-servers';
import { transition, type RestingMic, type VoiceEvent, type VoiceState } from './voice-machine';
import { voicePath, type VoicePath } from './voice-path';
import { VoicePlayback, type Settings } from './voice-playback';

import { SharePublisher, type ShareSnapshot } from './share-publisher';
import { ShareViewer } from './share-viewer';

type Device = { id: string; label: string };
export type VoiceSnapshot = {
  kind: VoiceState['kind'];
  error?: string;
  muted: boolean;
  deafened: boolean;
  pushToTalk: boolean;
  requesting: boolean;
  playbackBlocked: boolean;
  path: VoicePath;
  sharing: ShareSnapshot;
  screens: ShareViewer['snapshot'];
  processing: { echoCancellation: boolean; noiseSuppression: boolean; autoGainControl: boolean };
  participants: Array<{
    identity: string; name: string; local: boolean; speaking: boolean;
    muted: boolean; volume: number; locallyMuted: boolean;
  }>;
  input: string;
  output: string;
  inputs: Device[];
  outputs: Device[];
  supportsOutput: boolean;
};

type Session = {
  publisher: SharePublisher; viewer: ShareViewer;
  id: symbol; path: VoicePath; room: Room; cancel: AbortController;
  // A single SFU publication belongs to this grant. Capture tracks are
  // disposable and always stop synchronously when permission is withdrawn.
  publication?: Promise<LocalTrackPublication>;
};

/** Owned by one signed-in Groups view. Never includes live tracks or permission requests. */
export class VoicePreferences {
  input = '';
  output = '';
  processing = { echoCancellation: true, noiseSuppression: true, autoGainControl: true };
  initial: RestingMic = { kind: 'muted', mode: 'manual' };
  readonly listeners = new Map<string, Settings>();
}

// The server signs the account code as name and denies metadata changes.
// LiveKit identity is a fresh UUID for each grant, including rejoins.
function account(participant: Participant) {
  return participant.name || participant.identity;
}

export class VoiceEngine {
  readonly #changed: (snapshot: VoiceSnapshot) => void;
  readonly #playback: VoicePlayback;
  readonly #preferences: VoicePreferences;
  #state: VoiceState = { kind: 'idle' };
  #session?: Session;
  #track?: MediaStreamTrack;
  #requestTimer?: ReturnType<typeof setTimeout>;
  #devices: MediaDeviceInfo[] = [];
  #enumeration?: symbol;

  constructor(onChange: (snapshot: VoiceSnapshot) => void, preferences = new VoicePreferences()) {
    this.#changed = onChange;
    this.#preferences = preferences;
    this.#playback = new VoicePlayback(() => this.#emit(), preferences.listeners);
    this.#playback.selectOutput(preferences.output);
  }

  get snapshot(): VoiceSnapshot {
    const mic = this.#state.kind === 'connected' ? this.#state.mic : undefined;
    const room = mic && this.#session?.room;
    const participants = room ? [room.localParticipant, ...room.remoteParticipants.values()] : [];
    const devices = (kind: MediaDeviceKind) => this.#devices
      .filter((device) => device.kind === kind && device.deviceId)
      .map(({ deviceId: id, label }) => ({ id, label }));
    return {
      kind: this.#state.kind,
      muted: mic?.kind !== 'open',
      deafened: mic?.kind === 'deafened',
      pushToTalk: mic?.mode === 'ptt',
      requesting: mic?.kind === 'requesting',
      sharing: this.#session?.publisher.snapshot ?? { kind: 'idle' },
      screens: this.#session?.viewer.snapshot ?? [],
      playbackBlocked: this.#playback.blocked || !!this.#session?.viewer.audio.blocked,
      path: this.#session?.path ?? 'unknown',
      processing: { ...this.#preferences.processing },
      error: message(this.#state),
      participants: participants.map((participant: Participant) => {
        const local = participant === room?.localParticipant;
        const muted = local ? mic?.kind !== 'open' : !participant.isMicrophoneEnabled;
        return {
          identity: participant.identity,
          name: account(participant),
          local, muted, speaking: !muted && participant.isSpeaking,
          ...this.#playback.settings(account(participant)),
        };
      }),
      input: this.#preferences.input,
      output: this.#playback.output,
      inputs: devices('audioinput'),
      outputs: devices('audiooutput'),
      supportsOutput: typeof HTMLAudioElement !== 'undefined' && typeof HTMLAudioElement.prototype.setSinkId === 'function',
    };
  }

  #emit() {
    const snapshot = this.snapshot;
    // TrackSubscribed may arrive before connect resolves. Keep early sinks silent.
    this.#playback.sync(snapshot.kind !== 'connected' || snapshot.deafened);
    this.#session?.viewer.audio.sync(snapshot.kind !== 'connected' || snapshot.deafened);
    this.#changed(snapshot);
  }

  /** Update both LiveKit transports in place. Keep the selected pair until
   * the next negotiation and retain fresh credentials for new transports.
   * A rejection on one side must not prevent updating the other. */
  refreshIce(ice: IceConfiguration): boolean {
    if (!this.#session || this.#state.kind !== 'connected') return false;
    const engine = this.#session.room.engine;
    const manager = engine.pcManager;
    if (!manager) return false;
    const config = { ...engine.rtcConfig, iceServers: toRtcIceServers(ice) };
    // LiveKit applies the join policy to a copy of rtcConfig.
    if (engine.latestJoinResponse?.clientConfiguration?.forceRelay === ClientConfigSetting.ENABLED) {
      config.iceTransportPolicy = 'relay';
    }
    engine.rtcConfig = config;
    let applied = true;
    for (const transport of [manager.publisher, manager.subscriber]) {
      if (!transport) continue; // Single-PC mode has only a publisher.
      try {
        transport.setConfiguration(config);
      } catch {
        // Never log a rejected configuration or browser error containing credentials.
        applied = false;
      }
    }
    return applied;
  }

  async join(url: string, token: string, ice?: IceConfiguration): Promise<void> {
    if (this.#session) void this.leave();
    setLogLevel(LogLevel.silent);
    const room = new Room({ reconnectPolicy: { nextRetryDelayInMs: () => null } });
    const changed = () => { if (this.#session?.room === room) this.#emit(); };
    const viewer = new ShareViewer(room, changed);
    viewer.audio.selectOutput(this.#preferences.output);
    const session: Session = { viewer, publisher: new SharePublisher(room, changed), room, id: Symbol(), path: 'unknown', cancel: new AbortController() };
    this.#session = session;
    this.#state = transition(this.#state, { kind: 'join', session: session.id });
    this.#listen(session);
    this.#emit();
    if (this.#session !== session) return;
    const timeout = setTimeout(() => this.#fail(session), 20_000);
    try {
      const cancelled = new Promise<void>((resolve) => {
        session.cancel.signal.addEventListener('abort', () => resolve(), { once: true });
      });
      const connect = room.connect(url, token, {
        autoSubscribe: false, maxRetries: 0,
        ...(ice && { rtcConfig: { iceServers: toRtcIceServers(ice) } }),
      })
        .then(() => {
          if (this.#session !== session) void room.disconnect().catch(() => {});
        });
      await Promise.race([connect, cancelled]);
      if (this.#session !== session) return;
      this.#state = transition(this.#state, { kind: 'connected', session: session.id, initial: this.#preferences.initial });
      room.remoteParticipants.forEach((participant) => participant.trackPublications.forEach(subscribe));
      this.#emit();
      void this.#devicesChanged();
      void this.#measurePath(session);
    } catch {
      this.#fail(session);
    } finally {
      clearTimeout(timeout);
    }
  }

  async #measurePath(session: Session) {
    const manager = session.room.engine.pcManager;
    if (!manager) return;
    const sample = session.viewer.sampler(track => this.#playback.audiblePeriod(track));
    let reports: RTCStatsReport[] = [];
    try {
      const results = await Promise.all([manager.publisher.getStats(), manager.subscriber?.getStats()]);
      reports = results.filter((r): r is RTCStatsReport => r !== undefined);
    } catch {
      // A retiring transport may no longer expose statistics.
    }
    if (this.#session !== session) return;
    const states = [manager.publisher.getConnectionState()];
    if (manager.subscriber) states.push(manager.subscriber.getConnectionState());
    const path = voicePath(reports, states);
    sample?.(reports);
    const timer = setTimeout(() => void this.#measurePath(session), sample ? 2000 : 5000);
    session.cancel.signal.onabort = () => clearTimeout(timer);
    if (sample || path !== session.path) {
      session.path = path;
      this.#emit();
    }
  }

  #listen(session: Session) {
    const { room, cancel } = session;
    const options = { signal: cancel.signal };
    const release = () => this.keyUp();
    window.addEventListener('blur', release, options);
    window.addEventListener('pointercancel', release, options);
    document.addEventListener('visibilitychange', () => {
      if (this.#session !== session) return;
      if (document.hidden) {
        this.#control({ kind: 'hidden' });
      } else {
        this.#playback.resumePaused();
        session.viewer.audio.resumePaused();
        void this.#devicesChanged();
      }
    }, options);
    window.addEventListener('pagehide', () => { if (this.#session === session) void this.leave(); }, options);
    navigator.mediaDevices?.addEventListener('devicechange', () => { void this.#devicesChanged(); }, options);
    const changed = () => {
      if (this.#session !== session) return;
      session.viewer.sync();
      this.#emit();
    };
    const fail = () => this.#fail(session);
    room.on(RoomEvent.Disconnected, fail)
      .on(RoomEvent.SignalReconnecting, fail)
      .on(RoomEvent.Reconnecting, fail)
      .on(RoomEvent.ParticipantConnected, (participant: RemoteParticipant) => {
        if (this.#session !== session) return;
        participant.trackPublications.forEach(subscribe);
        changed();
      })
      .on(RoomEvent.ParticipantDisconnected, changed)
      .on(RoomEvent.TrackPublished, (publication) => {
        if (this.#session === session) subscribe(publication);
        changed();
      })
      .on(RoomEvent.TrackUnpublished, changed)
      .on(RoomEvent.TrackMuted, publication => {
        if (this.#session !== session) return;
        if (isRemoteTrack(publication.track)) this.#playback.interrupt(publication.track);
        changed();
      })
      .on(RoomEvent.TrackUnmuted, changed)
      .on(RoomEvent.ActiveSpeakersChanged, changed)
      .on(RoomEvent.TrackSubscribed, (track, publication, participant) => {
        if (this.#session !== session) return;
        const id = account(participant);
        this.#playback.attach(track, id);
        routeMicrophone(publication, this.#playback.settings(id));
        changed();
      })
      .on(RoomEvent.TrackUnsubscribed, (track) => {
        if (this.#session !== session) return;
        this.#playback.detach(track);
        session.viewer.audio.detach(track);
        changed();
      });
  }

  #fail(session: Session) {
    if (this.#session !== session) return;
    this.#rememberMic();
    this.#state = transition(this.#state, { kind: 'failed', session: session.id });
    void this.#dispose();
  }

  leave(): Promise<void> {
    this.#rememberMic();
    this.#state = transition(this.#state, { kind: 'leave' });
    return this.#dispose();
  }

  #rememberMic() {
    if (this.#state.kind !== 'connected') return;
    const { mic } = this.#state;
    this.#preferences.initial = { kind: mic.kind === 'deafened' ? 'deafened' : 'muted', mode: mic.mode };
  }

  async #dispose() {
    const session = this.#session;
    this.#session = undefined;
    this.#enumeration = undefined;
    session?.cancel.abort();
    session?.publisher.dispose();
    session?.viewer.dispose();
    this.#stop(session);
    this.#playback.clear();
    this.#emit();
    if (!session) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      await Promise.race([
        session.room.disconnect().catch(() => {}),
        new Promise<void>((resolve) => { timer = setTimeout(resolve, 2_000); }),
      ]);
    } finally {
      clearTimeout(timer);
    }
  }

  #stop(session?: Session) {
    clearTimeout(this.#requestTimer);
    const track = this.#track;
    this.#track = undefined;
    if (!track) return;
    track.enabled = false;
    track.stop();
    if (session?.publication) {
      void session.publication.then(publication => {
        if (this.#session === session && !this.#track) return publication.mute();
      }).catch(() => {});
    }
  }

  #control(event: VoiceEvent) {
    const session = this.#session;
    const next = transition(this.#state, event);
    if (!session || next === this.#state || next.kind !== 'connected') return;
    this.#state = next;
    if (next.mic.kind !== 'open') this.#stop(session);
    if (next.mic.kind === 'requesting') void this.#capture(session, next);
    this.#emit();
  }

  async #capture(session: Session, request: Extract<VoiceState, { kind: 'connected' }>) {
    let owner = request;
    const lost = () => {
      if (this.#state === owner) this.#control({ kind: 'lost', mic: owner.mic, reason: 'denied' });
    };
    this.#requestTimer = setTimeout(lost, 20_000);
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          deviceId: this.#preferences.input ? { exact: this.#preferences.input } : undefined,
          ...this.#preferences.processing, channelCount: 1,
        },
        video: false,
      });
      const [track] = stream.getAudioTracks();
      if (document.hidden || this.#state !== request || !track || track.readyState === 'ended') {
        stream.getTracks().forEach((item) => item.stop());
        lost();
        return;
      }
      this.#track = track;
      track.addEventListener('ended', () => {
        if (this.#track !== track || this.#state.kind !== 'connected') return;
        this.#control({ kind: 'lost', mic: this.#state.mic, reason: 'ended' });
      }, { once: true });
      const local = session.room.localParticipant;
      // Treat a live microphone as open before handing it to the SDK.
      // Publication may start sending before its promise resolves.
      this.#control({ kind: 'granted', mic: request.mic });
      if (this.#track !== track || this.#state.kind !== 'connected') return;
      owner = this.#state;
      // Re-publishing on every press can strand native subscribers on
      // the old RTP stream. Swap only the user-provided input instead.
      if (!session.publication) {
        const publishing = local.publishTrack(track, {
          source: Track.Source.Microphone, dtx: true, red: true, audioPreset: { maxBitrate: 32_000, priority: 'high' },
        });
        session.publication = publishing;
        try {
          await publishing;
        } catch (error) {
          if (session.publication === publishing) session.publication = undefined;
          throw error;
        }
      } else {
        const publication = await session.publication;
        if (this.#state !== owner) return;
        if (!publication.audioTrack) throw new Error('Microphone publication unavailable');
        await publication.audioTrack.replaceTrack(track, true);
        if (this.#state !== owner) return;
        await publication.unmute();
      }
      if (this.#state !== owner) return;
      clearTimeout(this.#requestTimer);
      void this.#devicesChanged();
    } catch {
      lost();
    }
  }

  #devicesChanged = async () => {
    const ticket = Symbol();
    this.#enumeration = ticket;
    try {
      const devices = await navigator.mediaDevices.enumerateDevices();
      if (ticket !== this.#enumeration) return;
      const inputs = (list: MediaDeviceInfo[]) => list
        .filter((d) => d.kind === 'audioinput' && d.deviceId).map((d) => d.deviceId);
      const { input } = this.#preferences;
      const present = inputs(devices);
      const before = inputs(this.#devices);
      // Without permission the browser hides which inputs there are.
      const hidden = this.#devices.some((d) => d.kind === 'audioinput' && !d.deviceId);
      // The system default may resolve to any input that was just connected.
      const returned = !hidden && present.some((id) => !before.includes(id) && (!input || id === input));
      this.#devices = devices;
      this.#playback.selectOutput(this.#preferences.output, devices);
      this.#session?.viewer.audio.selectOutput(this.#preferences.output, devices);
      if (input && !present.includes(input)) this.#control({ kind: 'missing' });
      // Whatever failed without it no longer applies. It stays muted.
      else this.#control({ kind: returned ? 'returned' : 'present' });
      this.#emit();
    } catch {
      // Listen-only still works when device enumeration is restricted.
    }
  };

  mute(muted: boolean) { this.#control({ kind: muted ? 'mute' : 'unmute' }); }
  deafen(deaf: boolean) {
    this.#control({ kind: deaf ? 'deafen' : 'undeafen' });
    // The selected input may have disappeared while deafened.
    if (!deaf && this.#state.kind === 'connected') void this.#devicesChanged();
  }
  pushToTalk(enabled: boolean) { this.#control({ kind: 'mode', mode: enabled ? 'ptt' : 'manual' }); }
  keyDown() { this.#control({ kind: 'down' }); }
  keyUp() { this.#control({ kind: 'up' }); }

  setProcessing(next: VoiceSnapshot['processing']) {
    const { echoCancellation, noiseSuppression, autoGainControl } = next;
    const prior = this.#preferences.processing;
    if (echoCancellation === prior.echoCancellation &&
        noiseSuppression === prior.noiseSuppression &&
        autoGainControl === prior.autoGainControl) return;
    this.#preferences.processing = { echoCancellation, noiseSuppression, autoGainControl };
    this.mute(true);
    this.#emit();
  }

  selectInput(id: string) {
    if (id === this.#preferences.input) return;
    this.#preferences.input = id;
    this.#enumeration = undefined;
    this.#control({ kind: 'input' });
    if (this.#state.kind === 'connected') void this.#devicesChanged();
    this.#emit();
  }

  selectOutput(id: string) {
    if (!this.snapshot.supportsOutput || this.#preferences.output === id) return;
    this.#preferences.output = id;
    this.#enumeration = undefined;
    this.#playback.selectOutput(id);
    this.#session?.viewer.audio.selectOutput(id);
    if (this.#state.kind === 'connected') void this.#devicesChanged();
    this.#emit();
  }

  resumeAudio() {
    this.#playback.resume();
    this.#session?.viewer.audio.resume();
  }

  share(profile: 'text' | 'motion', audio: boolean) {
    if (this.#state.kind === 'connected') void this.#session?.publisher.start(profile, audio);
  }

  pauseShare(paused: boolean) { void this.#session?.publisher.pause(paused); }
  stopShare() { this.#session?.publisher.stop(); }

  watch(id: string, enable: boolean) {
    if (this.#state.kind !== 'connected') return;
    this.#session?.viewer.watch(id, enable);
    this.#emit();
  }

  screenQuality(id: string, choice: 'auto' | 'saving') {
    this.#session?.viewer.quality(id, choice);
    this.#emit();
  }

  screenVolume(id: string, percent: number) {
    if (!Number.isFinite(percent)) return;
    this.#session?.viewer.volume(id, Math.min(100, Math.max(0, percent)), this.snapshot.deafened);
    this.#emit();
  }

  volume(identity: string, percent: number) {
    if (!Number.isFinite(percent)) return;
    this.#listenTo(identity, { volume: Math.min(100, Math.max(0, percent)) });
  }

  localMute(identity: string, muted: boolean) {
    this.#listenTo(identity, { locallyMuted: muted });
  }

  #listenTo(identity: string, change: Partial<Settings>) {
    const participant = this.#session?.room.remoteParticipants.get(identity);
    if (!participant) return;
    const id = account(participant);
    this.#playback.update(id, change, this.snapshot.deafened);
    const settings = this.#playback.settings(id);
    participant.trackPublications.forEach(publication => {
      if (publication.track) routeMicrophone(publication, settings);
    });
    this.#emit();
  }
}

function message(state: VoiceState): string | undefined {
  if (state.kind === 'failed') return 'Voice disconnected. Join again to retry.';
  if (state.kind !== 'connected' || state.mic.kind !== 'unavailable') return undefined;
  switch (state.mic.reason) {
    case 'missing': return 'Selected microphone unavailable. Choose a new input.';
    case 'denied': return 'Microphone unavailable. Check permissions and input, then try again.';
    case 'ended': return 'Microphone disconnected. Select an input and try again.';
  }
}

function routeMicrophone(publication: RemoteTrackPublication, settings: Settings) {
  if (publication.kind !== Track.Kind.Audio || publication.source !== Track.Source.Microphone) return;
  const enabled = !settings.locallyMuted && settings.volume > 0;
  if (publication.isEnabled !== enabled) publication.setEnabled(enabled);
}

function subscribe(publication: RemoteTrackPublication) {
  if (publication.kind === Track.Kind.Audio && publication.source === Track.Source.Microphone) {
    publication.setSubscribed(true);
  }
}
