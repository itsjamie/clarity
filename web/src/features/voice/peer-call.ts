import { Track, VideoQuality, type RemoteTrackPublication, type Room, type TrackPublishOptions } from 'livekit-client';
import type { IceConfiguration, MediaPreference, PeerEvent, PeerLink, PeerMedia, PeerRequest } from '@/generated/protocol';
import validate from '@/generated/peer-event-validator';
import { PeerConnection, type SendTracks } from './peer-connection';
import { available, routing, screenUpload, summary, type Routing } from './peer-machine';
import { ServerFeed } from './server-feed';
import type { ScreenEntry, ScreenPublication } from './share-viewer';
import type { PlaybackTrack, VoicePlayback } from './voice-playback';

export type LocalScreen = {
  id: string;
  video: MediaStreamTrack;
  settings: TrackPublishOptions;
  paused: boolean;
  audio?: MediaStreamTrack;
};

type Link = { connection: PeerConnection; link: PeerLink };

const microphoneOptions = {
  source: Track.Source.Microphone, dtx: true, red: true, audioPreset: { maxBitrate: 32_000, priority: 'high' },
} satisfies TrackPublishOptions;

/** One selection in the viewer survives switching between the direct track and
 * an SFU subscription. The sound belongs to the same selection. */
class Publication implements ScreenPublication {
  readonly trackSid: string;
  readonly source: Track.Source;
  readonly kind: Track.Kind;
  readonly #send: (request: PeerRequest) => void;
  isMuted = false;
  isEnabled = true;
  track?: PlaybackTrack;
  server?: RemoteTrackPublication;
  quality = VideoQuality.HIGH;

  constructor(id: string, video: boolean, send: (request: PeerRequest) => void) {
    this.trackSid = id;
    this.kind = video ? Track.Kind.Video : Track.Kind.Audio;
    this.source = video ? Track.Source.ScreenShare : Track.Source.ScreenShareAudio;
    this.#send = send;
  }

  setSubscribed(on: boolean) {
    if (this.kind === Track.Kind.Video) {
      this.#send(on ? { kind: 'watch', id: this.trackSid, saving: this.quality === VideoQuality.LOW }
        : { kind: 'stop', id: this.trackSid });
    }
  }

  setVideoQuality(quality: VideoQuality) {
    if (this.quality === quality) return;
    this.quality = quality;
    this.setSubscribed(true);
    this.server?.setVideoQuality(quality);
  }

  setEnabled(enabled: boolean) {
    this.isEnabled = enabled;
    this.server?.setEnabled(enabled);
  }
}

type Screen = ScreenEntry & { video: Publication; audio?: Publication };

/** The group lease owns this socket and every connection it announces.
 * LiveKit supplies presence and the shared upload only for a routed source. */
export class PeerCall {
  readonly kind = 'peers' as const;
  readonly #room: Room;
  readonly #socket: WebSocket;
  readonly #changed: () => void;
  readonly #microphone: VoicePlayback;
  readonly #links = new Map<string, Link>();
  readonly #screens = new Map<string, Screen>();
  readonly #playing = new Set<PlaybackTrack>();
  readonly #subscribed = new Set<RemoteTrackPublication>();
  readonly #speech = new Map<string, number>();
  readonly #feeds: { mic: ServerFeed; video: ServerFeed; audio: ServerFeed };
  #state: Routing = { kind: 'opening' };
  #ice?: IceConfiguration;
  #mic?: MediaStreamTrack;
  #screen?: LocalScreen;
  #timer?: ReturnType<typeof setTimeout>;
  readonly ready: Promise<void>;

  constructor(url: string, ticket: string, preference: MediaPreference, ice: IceConfiguration | undefined,
    room: Room, microphone: VoicePlayback, changed: () => void, fail: () => void) {
    this.#room = room;
    this.#ice = ice;
    this.#changed = changed;
    this.#microphone = microphone;
    this.#feeds = { mic: new ServerFeed(room, fail), video: new ServerFeed(room, fail), audio: new ServerFeed(room, fail) };
    const socket = new WebSocket(new URL('/api/v1/voice/peers', url));
    this.#socket = socket;
    this.ready = new Promise<void>((resolve, reject) => {
      socket.onopen = () => this.#send({ kind: 'hello', ticket, preference });
      socket.onclose = () => {
        reject(new Error('Peer signaling closed'));
        if (this.#state.kind !== 'closed') fail();
      };
      socket.onmessage = message => {
        if (this.#state.kind === 'closed') return;
        try {
          if (typeof message.data !== 'string') return fail();
          const event: unknown = JSON.parse(message.data);
          if (!validate(event)) return fail();
          const data = event as PeerEvent;
          if (data.kind === 'signal') return this.#links.get(data.link)?.connection.receive(data.signal);
          this.#state = routing(this.#state, data);
          if (this.#state.kind !== 'joined') return fail();
          if (data.kind === 'welcome') {
            resolve();
            void this.#sample(0);
          } else {
            this.#reconcile();
            changed();
          }
        } catch { fail(); }
      };
    });
  }

  #send = (message: PeerRequest) => {
    if (this.#state.kind !== 'closed' && this.#socket.readyState === WebSocket.OPEN) {
      this.#socket.send(JSON.stringify(message));
    }
  };

  get identity() { return this.#state.kind === 'joined' ? this.#state.identity : undefined; }
  get routes() {
    if (this.#state.kind !== 'joined') return;
    const { layout } = this.#state;
    let incoming = 0;
    for (const id of layout.legacy) {
      const participant = this.#room.remoteParticipants.get(id);
      if (!participant) continue;
      for (const item of participant.trackPublications.values()) {
        if (item.track && !item.isMuted && (item.source === Track.Source.Microphone || item.source === Track.Source.ScreenShare)) incoming++;
      }
    }
    return summary(layout, incoming);
  }
  // Read at the same instant as the room's RTP counters. Never retain
  // candidate addresses or reports in call state.
  async transportStats() {
    const samples = await Promise.all([...this.#links].map(async ([id, { connection }]) => ({
      id, connection, report: await connection.sample(false),
    })));
    const current = samples.filter(({ id, connection }) => this.#links.get(id)?.connection === connection);
    return {
      states: current.map(row => row.connection.state),
      reports: current.flatMap(row => row.report ?? []),
    };
  }

  microphones() {
    return [...this.#playing];
  }

  member(identity: string) {
    if (this.#state.kind === 'joined') return this.#state.layout.members.find(p => p.identity === identity);
  }

  allowsLegacy(identity: string) {
    return this.#state.kind === 'joined' && this.#state.layout.preference === 'server'
      && this.#state.layout.legacy.includes(identity);
  }

  screen(identity: string) { return this.#screens.get(identity); }
  speaking(identity: string) { return (this.#speech.get(identity) ?? 0) > performance.now(); }

  prefer(preference: MediaPreference) { this.#send({ kind: 'prefer', preference }); }

  refresh(ice: IceConfiguration) {
    this.#ice = ice;
    let ok = true;
    for (const { connection } of this.#links.values()) if (!connection.refresh(ice)) ok = false;
    return ok;
  }

  microphone(track?: MediaStreamTrack) {
    if (this.#mic === track) return;
    this.#mic = track;
    this.#publish();
  }

  share(screen?: LocalScreen) {
    this.#screen = screen;
    this.#publish();
  }

  #media(): PeerMedia {
    const screen = this.#screen;
    return { microphone: !!this.#mic, screen: !screen ? { kind: 'off' } :
      { kind: screen.paused ? 'paused' : 'live', id: screen.id, sound: !!screen.audio } };
  }

  #publish() {
    this.#send({ kind: 'publish', media: this.#media() });
    this.#reconcile();
  }

  #tracks(link: PeerLink): SendTracks | undefined {
    if (link.source.kind === 'microphone') return this.#mic && { primary: this.#mic };
    const screen = this.#screen;
    if (!screen || screen.paused) return;
    const { screenShareEncoding } = screen.settings;
    return { primary: screen.video, sound: screen.audio, bitrate: screenShareEncoding?.maxBitrate,
      fps: screenShareEncoding?.maxFramerate };
  }

  #reconcile() {
    if (this.#state.kind !== 'joined') return;
    const { layout, identity } = this.#state;
    const media = this.#media();
    const current = layout.links.filter(link => available(link, identity, media));
    for (const [id, { connection }] of this.#links) {
      if (!current.some(l => l.route.kind === 'peer' && l.route.id === id)) {
        this.#links.delete(id);
        connection.dispose();
      }
    }
    for (const link of current) {
      if (link.route.kind !== 'peer') continue;
      const id = link.route.id;
      const prior = this.#links.get(id);
      const tracks = link.publisher === identity ? this.#tracks(link) : undefined;
      if (prior) {
        if (tracks) prior.connection.update(tracks, link.saving);
      } else {
        const connection = new PeerConnection(id, link, this.#ice, tracks, this.#send, () => {
          if (this.#links.get(id)?.connection === connection) this.#changed();
        });
        this.#links.set(id, { link, connection });
      }
    }
    const microphone = current.some(link => link.publisher === identity
      && link.source.kind === 'microphone' && link.route.kind !== 'peer');
    this.#feeds.mic.set(microphone ? this.#mic : undefined, microphoneOptions);
    const upload = screenUpload(layout, identity, media);
    const screen = upload.kind === 'off' ? undefined : this.#screen;
    // The previous screen protocol filters its own metadata-backed tracks.
    // Use a separate name so those clients can discover the LiveKit fallback.
    const settings = screen && { ...screen.settings, name: 'clarity-peer-' + screen.id };
    this.#feeds.video.set(screen?.video, settings, upload);
    this.#feeds.audio.set(upload.kind === 'sending' ? screen?.audio : undefined, { source: Track.Source.ScreenShareAudio });
  }

  /** Reconcile actual SDK tracks and peer tracks by the authenticated
   * participant identity. Never play both copies at once. */
  sync() {
    if (this.#state.kind !== 'joined') return;
    const { identity, layout } = this.#state;
    const wanted = new Map<PlaybackTrack, string>();
    const subscriptions = new Set<RemoteTrackPublication>();
    const activeScreens = new Set<string>();
    for (const id of layout.legacy) {
      const person = this.#room.remoteParticipants.get(id);
      if (!person || !this.allowsLegacy(id)) continue;
      for (const item of person.trackPublications.values()) {
        if (item.source !== Track.Source.Microphone || item.kind !== Track.Kind.Audio) continue;
        subscriptions.add(item);
        if (item.track) wanted.set(item.track, person.name || id);
      }
    }
    for (const member of layout.members) {
      const id = member.identity;
      const person = this.#room.remoteParticipants.get(id);
      if (id === identity || !person) continue;
      const incoming = (kind: PeerLink['source']['kind']) =>
        layout.links.find(l => l.publisher === id && l.source.kind === kind);
      const publication = (source: Track.Source) => {
        const item = [...person.trackPublications.values()].find(p => p.source === source);
        if (item) subscriptions.add(item);
        return item;
      };
      const mic = incoming('microphone');
      if (mic) {
        const track = mic.route.kind === 'peer' ? this.#links.get(mic.route.id)?.connection.received.audio
          : publication(Track.Source.Microphone)?.track;
        if (track) wanted.set(track, person.name || id);
      }
      const screen = member.media.screen;
      if (screen.kind === 'off') continue;
      activeScreens.add(id);
      let view = this.#screens.get(id);
      if (!view || view.id !== screen.id) {
        view = { id: screen.id, identity: id, video: new Publication(screen.id, true, this.#send) };
        this.#screens.set(id, view);
      }
      const link = incoming('screen');
      const direct = link?.route.kind === 'peer' ? this.#links.get(link.route.id)?.connection.received : undefined;
      const server = link && link.route.kind !== 'peer';
      const video = server ? publication(Track.Source.ScreenShare) : undefined;
      if (video && video !== view.video.server) video.setVideoQuality(view.video.quality);
      view.video.server = video;
      view.video.isMuted = screen.kind === 'paused';
      const primary = direct?.video;
      view.video.track = primary ? { kind: Track.Kind.Video, source: Track.Source.ScreenShare, mediaStreamTrack: primary } : video?.track;
      if (screen.sound) {
        view.audio ??= new Publication(screen.id, false, this.#send);
        const sound = server ? publication(Track.Source.ScreenShareAudio) : undefined;
        if (sound && sound !== view.audio.server && !view.audio.isEnabled) sound.setEnabled(false);
        view.audio.server = sound;
        view.audio.isMuted = view.video.isMuted;
        view.audio.track = direct?.audio ?? view.audio.server?.track;
      } else view.audio = undefined;
    }
    for (const id of this.#screens.keys()) if (!activeScreens.has(id)) this.#screens.delete(id);
    for (const track of this.#playing) {
      if (!wanted.has(track)) {
        this.#microphone.detach(track);
        this.#playing.delete(track);
      }
    }
    for (const [track, key] of wanted) {
      this.#playing.add(track);
      this.#microphone.attach(track, key);
    }
    for (const old of this.#subscribed) {
      if (!subscriptions.has(old)) {
        this.#subscribed.delete(old);
        old.setSubscribed(false);
      }
    }
    for (const next of subscriptions) {
      if (!this.#subscribed.has(next)) {
        this.#subscribed.add(next);
        next.setSubscribed(true);
      }
    }
  }

  async #sample(tick: number) {
    if (this.#state.kind !== 'joined') return;
    const active = new Set<string>();
    // The outgoing copies all use the same microphone. One copy supplies
    // its local meter. Read all senders only on the feedback interval.
    const identity = this.#state.identity;
    const links = [...this.#links];
    const local = links.find(([, { link }]) => link.publisher === identity && link.source.kind === 'microphone');
    await Promise.all(links.map(async ([id, { link, connection }]) => {
      if (tick && (link.source.kind !== 'microphone' || (link.publisher === identity && id !== local?.[0]))) return;
      const report = await connection.sample(tick === 0);
      if (this.#links.get(id)?.connection !== connection || !report) return;
      if (link.source.kind === 'microphone') {
        const levels: Iterable<{ type: string; audioLevel?: number }> = report.values();
        for (const row of levels) {
          if ((row.type === 'inbound-rtp' || row.type === 'media-source') && (row.audioLevel ?? 0) > 0.012) active.add(link.publisher);
        }
      }
    }));
    if (this.#state.kind !== 'joined') return;
    const now = performance.now();
    let changed = false;
    for (const id of active) {
      if (!this.#speech.has(id)) changed = true;
      this.#speech.set(id, now + 600);
    }
    for (const [id, deadline] of this.#speech) {
      if (now >= deadline) { this.#speech.delete(id); changed = true; }
    }
    if (changed) this.#changed();
    this.#timer = setTimeout(() => void this.#sample((tick + 1) % 8), 250);
  }

  dispose() {
    this.#state = routing(this.#state, { kind: 'close' });
    clearTimeout(this.#timer);
    for (const { connection } of this.#links.values()) connection.dispose();
    this.#links.clear();
    for (const feed of Object.values(this.#feeds)) feed.set();
    for (const track of this.#playing) this.#microphone.detach(track);
    this.#playing.clear();
    this.#socket.close();
  }
}
