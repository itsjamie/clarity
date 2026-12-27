import { ClientConfigSetting } from '@livekit/protocol';
import {
  EngineEvent, LogLevel, Room, RoomEvent, Track, isRemoteTrack, setLogLevel,
  type LocalTrackPublication, type Participant, type RemoteParticipant, type RemoteTrackPublication,
} from 'livekit-client';
import type { IceConfiguration } from '@/generated/protocol';
import { toRtcIceServers } from '@/lib/webrtc/ice-servers';
import { forceRelayEnabled } from '@/lib/settings/app-settings';
import { PeerCall } from './peer-call';
import { ScreenChannel } from './screen-channel';
import type { RouteSummary } from './peer-machine';
import { choosesOutput, devicesOf, type Device } from './devices';
import { heard, resting, transition, type Mic, type VoiceEvent, type VoiceGrant, type VoiceState } from './voice-machine';
import { voicePath, type VoicePath } from './voice-path';
import { VoicePlayback, type Settings } from './voice-playback';
import { VoicePreferences } from './voice-preferences';

import { SharePublisher, type ShareSnapshot } from './share-publisher';
import { ShareViewer } from './share-viewer';

export type MicNotice = 'reconnected' | Extract<Mic, { kind: 'unavailable' }>['reason'];
export type VoiceSnapshot = {
  kind: VoiceState['kind'];
  muted: boolean;
  deafened: boolean;
  pushToTalk: boolean;
  requesting: boolean;
  /** Why the microphone is closed although nobody closed it. */
  notice?: MicNotice;
  playbackBlocked: boolean;
  path: VoicePath;
  routing?: RouteSummary;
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
  control?: PeerCall | ScreenChannel;
  readonly peers?: PeerCall;
  publisher: SharePublisher; viewer: ShareViewer;
  id: symbol; path: VoicePath; room: Room; cancel: AbortController;
  // A single SFU publication belongs to this grant. Capture tracks are
  // disposable and always stop synchronously when permission is withdrawn.
  publication?: Promise<LocalTrackPublication>;
};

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
    this.#playback = new VoicePlayback(() => this.#emit(), preferences.listeners, Track.Source.Microphone, preferences.volumeFor);
    this.#playback.selectOutput(preferences.output);
  }

  get #deafened() {
    const mic = this.#state.kind === 'connected' ? this.#state.mic : undefined;
    return mic?.kind === 'deafened' || (mic?.kind === 'testing' && mic.then === 'deafened');
  }

  get snapshot(): VoiceSnapshot {
    const mic = this.#state.kind === 'connected' ? this.#state.mic : undefined;
    const room = mic && this.#session?.room;
    const peers = this.#session?.peers;
    const participants = room ? [room.localParticipant, ...room.remoteParticipants.values()] : [];
    return {
      kind: this.#state.kind,
      muted: !mic || !heard(mic),
      deafened: this.#deafened,
      pushToTalk: mic?.mode === 'ptt',
      requesting: mic?.kind === 'requesting',
      notice: mic?.kind === 'unavailable' ? mic.reason : mic?.kind === 'reconnected' ? mic.kind : undefined,
      sharing: this.#session?.publisher.snapshot ?? { kind: 'idle' },
      screens: this.#session?.viewer.snapshot ?? [],
      playbackBlocked: this.#playback.blocked || !!this.#session?.viewer.audio.blocked,
      path: this.#session?.path ?? 'unknown',
      routing: peers?.routes,
      processing: { ...this.#preferences.processing },
      participants: participants.map((participant: Participant) => {
        const local = participant === room?.localParticipant;
        const member = peers?.member(participant.identity);
        const legacy = !peers || peers.allowsLegacy(participant.identity);
        const muted = local ? !mic || !heard(mic) : !(member?.media.microphone ?? (legacy && participant.isMicrophoneEnabled));
        const reported = participant.isSpeaking || !!peers?.speaking(participant.identity);
        return {
          identity: participant.identity,
          name: account(participant),
          local, muted, speaking: !muted && (local ? reported : this.#playback.speaking(account(participant), reported)),
          ...this.#playback.settings(account(participant)),
        };
      }),
      input: this.#preferences.input,
      output: this.#playback.output,
      inputs: devicesOf('audioinput', this.#devices),
      outputs: devicesOf('audiooutput', this.#devices),
      supportsOutput: choosesOutput(),
    };
  }

  #emit() {
    // TrackSubscribed can arrive early. Mix before deriving the speaking rings.
    const silent = this.#state.kind !== 'connected' || this.#deafened;
    this.#playback.sync(silent);
    this.#session?.viewer.audio.sync(silent);
    this.#changed(this.snapshot);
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
    return (this.#session.peers?.refresh(ice) ?? true) && applied;
  }

  /** `back` says that this continues a call after a lost connection. */
  async join(url: string, token: string, ice?: IceConfiguration, back = false, grant: VoiceGrant = { kind: 'legacy' }): Promise<void> {
    if (this.#session) void this.leave();
    setLogLevel(LogLevel.silent);
    const room = new Room({ reconnectPolicy: { nextRetryDelayInMs: () => null } });
    const changed = () => { if (this.#session?.room === room) this.#emit(); };
    const viewer = new ShareViewer(room, changed);
    viewer.audio.selectOutput(this.#preferences.output);
    if (!back) {
      this.#preferences.sharing = { kind: 'idle' };
      this.#preferences.routing = forceRelayEnabled() ? 'server' : 'automatic';
    }
    const publisher = new SharePublisher(room, changed, this.#preferences.sharing);
    const session: Session = {
      viewer, publisher, room, id: Symbol(), path: 'unknown', cancel: new AbortController(),
      get peers() { return this.control?.kind === 'peers' ? this.control : undefined; },
    };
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
      if (grant.kind !== 'legacy') {
        const sync = () => {
          if (this.#session !== session) return;
          session.peers?.sync();
          viewer.sync();
          this.#emit();
        };
        const fail = () => this.#fail(session);
        const control = grant.kind === 'peers'
          ? new PeerCall(url, grant.ticket, this.#preferences.routing, ice, room, this.#playback, sync, fail)
          : new ScreenChannel(url, grant.ticket, room, sync, fail);
        session.control = publisher.screens = viewer.screens = control;
        await Promise.race([control.ready, cancelled]);
        if (this.#session !== session) return;
      }
      const connect = room.connect(url, token, {
        autoSubscribe: false, maxRetries: 0,
        ...(ice && { rtcConfig: { iceServers: toRtcIceServers(ice) } }),
      })
        .then(() => {
          if (this.#session !== session) void room.disconnect().catch(() => {});
        });
      await Promise.race([connect, cancelled]);
      if (this.#session !== session) return;
      if (session.control && session.control.identity !== room.localParticipant.identity) return this.#fail(session);
      if (!session.control) {
        room.engine.on(EngineEvent.SubscribedQualityUpdate, update => {
          if (this.#session !== session) return;
          // LiveKit batches subscriber-only roster updates separately from Watch.
          publisher.subscription({ kind: 'quality', update, occupied: room.remoteParticipants.size > 0 });
        });
      }
      const { initial } = this.#preferences;
      this.#state = transition(this.#state, { kind: 'connected', session: session.id,
        initial: initial.kind === 'reconnected' && !back ? { kind: 'muted', mode: initial.mode } : initial });
      room.remoteParticipants.forEach((participant) => {
        if (!session.peers) participant.trackPublications.forEach(subscribe);
      });
      session.peers?.sync();
      viewer.sync();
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
    const direct = session.peers?.transportStats();
    let reports: RTCStatsReport[] = [];
    try {
      const results = await Promise.all([manager.publisher.getStats(), manager.subscriber?.getStats()]);
      reports = results.filter((r): r is RTCStatsReport => r !== undefined);
    } catch {
      // A retiring transport may no longer expose statistics.
    }
    const peerStats = await direct;
    if (this.#session !== session) return;
    const states = [manager.publisher.getConnectionState()];
    if (manager.subscriber) states.push(manager.subscriber.getConnectionState());
    if (states.includes('closed')) {
      // Chrome closes every connection when the computer goes to sleep. LiveKit
      // takes twelve seconds more to notice, and until then nobody hears anybody.
      this.#fail(session);
      return;
    }
    const server = !session.peers || !!session.peers.routes?.server;
    const media = [...(server ? reports : []), ...(peerStats?.reports ?? [])];
    const path = voicePath(media, [...(server ? states : []), ...(peerStats?.states ?? [])]);
    sample?.(media);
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
      session.peers?.sync();
      session.viewer.sync();
      this.#emit();
    };
    const fail = () => this.#fail(session);
    room.on(RoomEvent.Disconnected, fail)
      .on(RoomEvent.SignalReconnecting, fail)
      .on(RoomEvent.Reconnecting, fail)
      .on(RoomEvent.ParticipantConnected, (participant: RemoteParticipant) => {
        if (this.#session !== session) return;
        if (room.remoteParticipants.size) session.publisher.subscription({ kind: 'joined' });
        if (!session.peers) participant.trackPublications.forEach(subscribe);
        changed();
      })
      .on(RoomEvent.ParticipantDisconnected, () => {
        if (this.#session === session && !room.remoteParticipants.size) session.publisher.subscription({ kind: 'clear' });
        changed();
      })
      .on(RoomEvent.TrackPublished, publication => {
        if (this.#session === session && !session.peers) subscribe(publication);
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
        if (!session.peers) this.#playback.attach(track, id);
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
    this.#remember();
    this.#state = transition(this.#state, { kind: 'failed', session: session.id });
    void this.#dispose();
  }

  leave(): Promise<void> {
    this.#remember();
    this.#state = transition(this.#state, { kind: 'leave' });
    return this.#dispose();
  }

  /** For the next session, should this call go on after a lost connection. */
  #remember() {
    if (this.#state.kind !== 'connected' || !this.#session) return;
    this.#preferences.initial = resting(this.#state.mic);
    this.#preferences.sharing = this.#session.publisher.afterLoss;
  }

  async #dispose() {
    const session = this.#session;
    this.#session = undefined;
    this.#enumeration = undefined;
    session?.cancel.abort();
    session?.publisher.dispose();
    session?.viewer.dispose();
    this.#stop(session);
    if (session?.control?.kind === 'screens') session.control.close();
    else session?.peers?.dispose();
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
    if (track) {
      track.enabled = false;
      track.stop();
    }
    session?.peers?.microphone();
    void session?.publication?.then(publication => {
      // One microphone replaces another without looking muted to the others.
      if (this.#session === session && !this.#heard()) return publication.mute();
    }).catch(() => {});
  }

  #heard() { return this.#state.kind === 'connected' && heard(this.#state.mic); }

  #control(event: VoiceEvent) {
    const session = this.#session;
    const next = transition(this.#state, event);
    if (!session || next === this.#state || next.kind !== 'connected') return;
    this.#state = next;
    if (next.mic.kind !== 'open') this.#stop(session);
    if (next.mic.kind === 'requesting' || next.mic.kind === 'replacing') void this.#capture(session, next);
    this.#emit();
  }

  async #capture(session: Session, request: Extract<VoiceState, { kind: 'connected' }>) {
    let owner = request;
    const lost = (reason: 'blocked' | 'failed') => {
      if (this.#state === owner) this.#control({ kind: 'lost', mic: owner.mic, reason });
    };
    // Without a grant by then, nobody answered the browser's question.
    this.#requestTimer = setTimeout(() => lost(owner === request ? 'blocked' : 'failed'), 20_000);
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          deviceId: this.#preferences.input ? { exact: this.#preferences.input } : undefined,
          ...this.#preferences.processing, channelCount: 1,
        },
        video: false,
      });
      const [track] = stream.getAudioTracks();
      // Nobody looks at a hidden page, so nothing new opens there. A replacement goes on.
      const unseen = document.hidden && request.mic.kind === 'requesting';
      if (unseen || this.#state !== request || !track || track.readyState === 'ended') {
        stream.getTracks().forEach((item) => item.stop());
        lost('failed');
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
      if (session.peers) {
        session.peers.microphone(track);
        clearTimeout(this.#requestTimer);
        void this.#devicesChanged();
        return;
      }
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
    } catch (error) {
      lost(error instanceof DOMException && error.name === 'NotAllowedError' ? 'blocked' : 'failed');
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
      // A choice from an earlier visit is not gone while the browser still hides them.
      const concealed = devices.some((d) => d.kind === 'audioinput' && !d.deviceId);
      if (input && !concealed && !present.includes(input)) this.#control({ kind: 'missing' });
      // Whatever failed without it no longer applies. It stays muted.
      else this.#control({ kind: returned ? 'returned' : 'present' });
      this.#emit();
    } catch {
      // Listen-only still works when device enumeration is restricted.
    }
  };

  mute(muted: boolean) { this.#control({ kind: muted ? 'mute' : 'unmute' }); }
  useServer(enabled: boolean) {
    this.#preferences.routing = enabled ? 'server' : 'automatic';
    this.#session?.peers?.prefer(this.#preferences.routing);
  }
  deafen(deaf: boolean) {
    this.#control({ kind: deaf ? 'deafen' : 'undeafen' });
    // The selected input may have disappeared while deafened.
    if (!deaf && this.#state.kind === 'connected') void this.#devicesChanged();
  }
  pushToTalk(enabled: boolean) {
    this.#preferences.choose({ pushToTalk: enabled });
    this.#control({ kind: 'mode', mode: enabled ? 'ptt' : 'manual' });
  }
  /** Lends the microphone to a test that nobody else hears. Its end puts everything back. */
  test(on: boolean) {
    this.#control({ kind: on ? 'test' : 'tested' });
    // The test may have shown the names of the devices, or that the selected one is gone.
    if (!on && this.#state.kind === 'connected') void this.#devicesChanged();
  }
  keyDown() { this.#control({ kind: 'down' }); }
  keyUp() { this.#control({ kind: 'up' }); }

  setProcessing(next: VoiceSnapshot['processing']) {
    const { echoCancellation, noiseSuppression, autoGainControl } = next;
    const prior = this.#preferences.processing;
    if (echoCancellation === prior.echoCancellation &&
        noiseSuppression === prior.noiseSuppression &&
        autoGainControl === prior.autoGainControl) return;
    this.#preferences.processing = { echoCancellation, noiseSuppression, autoGainControl };
    this.#control({ kind: 'processing' });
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

  pauseShare(paused: boolean) { this.#session?.publisher.pause(paused); }
  stopShare() { this.#session?.publisher.stop(); }
  /** Whether the others hear what you share, from now on. */
  shareSound(audible: boolean) { this.#session?.publisher.shareSound(audible); }
  /** Puts away what was said about a share that ended, failed, could not change or has no sound. */
  dismissShare() { this.#session?.publisher.dismiss(); }

  /** A fifth screen needs an explicit choice of which of the four to replace. */
  watch(id: string, enable: boolean, instead?: string) {
    if (this.#state.kind !== 'connected') return;
    this.#session?.viewer.watch(id, enable, instead);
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
    if (change.volume !== undefined && participant.name) this.#preferences.rememberVolume(participant.name, settings.volume);
    participant.trackPublications.forEach(publication => {
      if (publication.track) routeMicrophone(publication, settings);
    });
    this.#emit();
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
