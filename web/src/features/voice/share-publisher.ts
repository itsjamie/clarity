import { Track, VideoPreset, type LocalTrack, type LocalTrackPublication, type Room, type TrackPublishOptions } from 'livekit-client';
import { captureProblem } from '@/lib/media/capture-problem';
import { onSoundEnded } from '@/lib/media/sound-ended';
import { afterLoss, audience, transition, wants, type Audience, type AudienceEvent, type NotSharing,
  type ShareEvent, type ShareState } from './share-publisher-machine';
import type { ScreenChannel } from './screen-channel';
import { publishScreenTrack, replaceScreenTrack, sendScreenTrack } from './server-feed';

type Profile = 'text' | 'motion';

/** What is shared, for its owner to see. */
export interface ShareSource {
  track: MediaStreamTrack;
  /** What the browser calls the kind of source: monitor, window or browser. */
  surface?: string;
  label: string;
  /** Whether it goes along. Missing was asked for, but the source has none, and nobody has read that yet. */
  sound: 'on' | 'off' | 'missing';
}

export type ShareSnapshot =
  | NotSharing
  | { kind: 'choosing' }
  | { kind: 'starting'; source: ShareSource }
  | { kind: 'live' | 'paused'; source: ShareSource;
      change: { kind: 'none' | 'refused' | 'choosing' } | { kind: 'taking'; source: ShareSource } };

interface Capture {
  readonly ticket: symbol;
  readonly stream: MediaStream;
  readonly video: MediaStreamTrack;
  readonly options: TrackPublishOptions;
  sound: MediaStreamTrack | Exclude<ShareSource['sound'], 'on'>;
  timeout?: ReturnType<typeof setTimeout>;
}

export class SharePublisher {
  screens?: Pick<ScreenChannel, 'share'>;
  #screenId?: string;
  readonly #room: Room;
  readonly #changed: () => void;
  #state: ShareState;
  readonly #captures = new Map<symbol, Capture>();
  /** Whether sound goes out, of every source that has some. */
  #audible = false;
  #audience: Audience = { kind: 'unwatched' };
  #published: { picture?: LocalTrackPublication; sound?: LocalTrackPublication } = {};
  // Serialize SFU mutations, never the picker, a pause or stopping browser capture.
  #queue = Promise.resolve();

  /** `before` is what is still to be said about an earlier share of this call. */
  constructor(room: Room, changed: () => void, before: NotSharing = { kind: 'idle' }) {
    this.#room = room;
    this.#changed = changed;
    this.#state = before;
  }

  /** What to say about it if the connection to the call is lost now. */
  get afterLoss() { return afterLoss(this.#state); }

  get snapshot(): ShareSnapshot {
    const state = this.#state;
    switch (state.kind) {
      case 'disposed': return { kind: 'idle' };
      case 'choosing': return { kind: 'choosing' };
      case 'starting': return { kind: 'starting', source: this.#source(state.ticket) };
      case 'live':
      case 'paused': {
        const { kind, ticket, change } = state;
        return { kind, source: this.#source(ticket),
          change: change.kind === 'taking' ? { kind: 'taking', source: this.#source(change.next) } : { kind: change.kind } };
      }
      default: return state;
    }
  }

  #source(ticket: symbol): ShareSource {
    const { video, sound } = this.#captures.get(ticket)!;
    return {
      track: video, surface: video.getSettings().displaySurface, label: video.label,
      sound: !this.#audible ? 'off' : typeof sound === 'string' ? sound : 'on',
    };
  }

  #send(event: ShareEvent) {
    const next = transition(this.#state, event);
    if (next === this.#state) return false;
    this.#state = next;
    for (const capture of this.#captures.values()) if (!wants(next, capture.ticket)) this.#release(capture);
    if (!this.#onAir() && this.#screenId) {
      this.#screenId = undefined;
      this.screens?.share();
    }
    if (!this.#onAir()) void this.#enqueue(() => this.#withdraw());
    if (next.kind !== 'disposed') this.#changed();
    return true;
  }

  #onAir() { return this.#state.kind === 'live' || this.#state.kind === 'paused'; }

  #release(capture: Capture) {
    clearTimeout(capture.timeout);
    this.#captures.delete(capture.ticket);
    capture.stream.getTracks().forEach(track => track.stop());
  }

  #enqueue(task: () => Promise<void>) {
    this.#queue = this.#queue.then(task).catch(() => {});
    return this.#queue;
  }

  stop() { this.#send({ kind: 'stop' }); }
  dispose() { this.#send({ kind: 'dispose' }); }

  /** Only calls without a control socket use LiveKit subscription feedback. */
  subscription(event: AudienceEvent) {
    if (this.screens || (!this.#onAir() && this.#state.kind !== 'starting')) return;
    const next = audience(this.#audience, this.#published.picture?.trackSid, event);
    if (this.#audience === next) return;
    this.#audience = next;
    this.#upload();
  }

  /** Puts away what was said about the share, and else that its sound is missing. */
  dismiss() {
    if (this.#send({ kind: 'dismiss' }) || !('ticket' in this.#state)) return;
    const capture = this.#captures.get(this.#state.ticket);
    if (capture?.sound !== 'missing') return;
    capture.sound = 'off';
    this.#changed();
  }

  /** Takes effect at once, whatever is still being published. */
  pause(paused: boolean) {
    if (this.#send({ kind: paused ? 'pause' : 'resume' })) void this.#align();
  }

  /** Holds the sound back or lets it out, as fast. The browser goes on capturing it, so it asks nothing again. */
  shareSound(audible: boolean) {
    if (audible === this.#audible) return;
    this.#audible = audible;
    void this.#align();
    this.#changed();
  }

  async start(profile: Profile, audio: boolean) {
    const ticket = Symbol();
    if (!this.#send({ kind: 'start', ticket })) return;
    this.shareSound(audio);
    let stream: MediaStream;
    try {
      stream = await pick(profile, audio);
    } catch (error) {
      const problem = captureProblem(error);
      this.#send(problem ? { kind: 'failed', ticket, reason: problem === 'blocked' ? 'blocked' : 'failed' }
        : { kind: 'cancelled', ticket });
      return;
    }
    const [video] = stream.getVideoTracks();
    const sound = audio ? stream.getAudioTracks()[0] ?? 'missing' : 'off';
    stream.getTracks().forEach(track => { if (track !== video && track !== sound) track.stop(); });
    if (!video || video.readyState === 'ended') {
      stream.getTracks().forEach(track => track.stop());
      this.#send({ kind: 'failed', ticket, reason: 'failed' });
      return;
    }
    const capture: Capture = { ticket, stream, video, sound, options: encoding(video, profile) };
    this.#captures.set(ticket, capture);
    if (!this.#send({ kind: 'selected', ticket })) return this.#release(capture);
    video.addEventListener('ended', () => this.#send({ kind: 'ended', ticket }), { once: true });
    onSoundEnded(stream, () => {
      capture.sound = 'missing';
      if (this.#wants(ticket)) void this.#align();
      this.#changed();
    });
    // People can take as long as they like in the browser's picker, the server cannot.
    capture.timeout = setTimeout(() => this.#send({ kind: 'failed', ticket, reason: 'failed' }), 60_000);
    await this.#enqueue(() => this.#deliver(capture));
  }

  #wants(ticket: symbol) { return wants(this.#state, ticket); }

  /** Publishes a source, or puts it into the share that is already on the air. */
  async #deliver(capture: Capture) {
    const { ticket, options } = capture;
    if (!this.#wants(ticket)) return;
    if (this.screens) {
      if (!this.#send({ kind: 'published', ticket })) return;
      clearTimeout(capture.timeout);
      this.#screenId ??= crypto.randomUUID();
      await this.#align();
      return;
    }
    const failed = () => this.#send({ kind: 'failed', ticket, reason: 'failed' });
    const carried = this.#onAir() && await this.#carry(capture).then(() => true, () => false);
    if (!carried && this.#onAir()) {
      failed();
      return this.#restore();
    }
    if (!this.#wants(ticket)) return this.#restore();
    if (!carried) {
      // There is nothing to put it into, or that closed along with the old source.
      await this.#withdraw();
      try {
        this.#published.picture = await this.#announce(capture.video, options, ticket);
      } catch {
        failed();
      }
    }
    if (!this.#send({ kind: 'published', ticket })) return this.#restore();
    clearTimeout(capture.timeout);
    await this.#carrySound(capture);
    await this.#align();
  }

  /** Swaps the picture of the running publication. Whoever watches goes on watching. */
  async #carry({ video, options }: Capture) {
    const { picture } = this.#published;
    const track = picture?.videoTrack;
    if (!track) throw new Error('Nothing is published');
    // LiveKit works out the layers from these when the size of the picture changes.
    track.publishOptions = { ...options, simulcast: false };
    track.lastEncodedDimensions = undefined;
    await this.#replace(track, video);
    if (!picture.track) throw new Error('The publication ended');
    if (options.degradationPreference) await track.setDegradationPreference(options.degradationPreference);
  }

  /** A share whose change failed carries its old source again. */
  async #restore() {
    const state = this.#state;
    if (state.kind !== 'live' && state.kind !== 'paused') return;
    const current = this.#captures.get(state.ticket);
    const track = this.#published.picture?.videoTrack;
    if (!current || !track || track.mediaStreamTrack === current.video) return;
    await this.#carry(current).catch(() => { this.#send({ kind: 'failed', ticket: current.ticket, reason: 'failed' }); });
    await this.#align();
  }

  async #carrySound(capture: Capture) {
    const { sound } = capture;
    if (typeof sound === 'string') return;
    try {
      const before = this.#published.sound?.audioTrack;
      if (before) await this.#replace(before, sound);
      else this.#published.sound = await this.#announce(sound, { source: Track.Source.ScreenShareAudio }, capture.ticket);
    } catch {
      // The picture is worth more than nothing. Say that it comes without sound.
      sound.stop();
      capture.sound = 'missing';
      this.#changed();
    }
  }

  /** Single-encoding tracks can be discovered from SDP alone. LiveKit's
   * upstream pause advertises a muted screen, which nobody could select. */
  #announce(track: MediaStreamTrack, options: TrackPublishOptions, ticket: symbol) {
    return publishScreenTrack(this.#room, track, { ...options, simulcast: false }, sender => {
      void sender.replaceTrack(null).catch(() => {
        track.stop();
        this.#send({ kind: 'failed', ticket, reason: 'failed' });
      });
    });
  }

  async #replace(track: LocalTrack, next: MediaStreamTrack) {
    try {
      await replaceScreenTrack(track, next);
    } finally {
      this.#upload();
    }
  }

  #upload() {
    const state = this.#state;
    if (state.kind !== 'live' && state.kind !== 'paused') return;
    const { picture, sound } = this.#published;
    const watched = state.kind === 'live' && this.#audience.kind === 'watching'
      && this.#audience.id === picture?.trackSid;
    const send = (track: LocalTrack | undefined, enabled: boolean) => {
      if (!track?.sender) return;
      const audience = this.#audience;
      void sendScreenTrack(track.sender, enabled ? track.mediaStreamTrack : null).catch(() => {
        if (audience === this.#audience && this.#state === state) {
          this.#send({ kind: 'failed', ticket: state.ticket, reason: 'failed' });
        }
      });
    };
    send(picture?.videoTrack, watched);
    send(sound?.audioTrack, watched && this.#source(state.ticket).sound === 'on');
  }

  /** Opens and closes what is captured to match the state, at once. LiveKit cannot do
   * that for a track that is still being published, and never opens one that it did not
   * close. Then mutes and unmutes what is published, which tells the viewers. They take
   * a screen whose sound alone is muted for one without sound, so the picture goes first
   * and comes back last. */
  async #align() {
    const state = this.#state;
    if (state.kind !== 'live' && state.kind !== 'paused') return;
    const { ticket, kind } = state;
    for (const { stream } of this.#captures.values()) {
      open(stream.getVideoTracks(), kind === 'live');
      open(stream.getAudioTracks(), kind === 'live' && this.#audible);
    }
    if (this.screens && this.#screenId) {
      const capture = this.#captures.get(ticket)!;
      this.screens.share({ id: this.#screenId, video: capture.video, settings: capture.options, paused: kind === 'paused',
        audio: this.#audible && typeof capture.sound !== 'string' ? capture.sound : undefined });
      return;
    }
    const { picture, sound } = this.#published;
    this.#upload();
    try {
      if (kind === 'paused') return void await Promise.all([picture?.mute(), sound?.mute()]);
      await (this.#source(ticket).sound === 'on' ? sound?.unmute() : sound?.mute());
      if (this.#state.kind === kind && this.#state.ticket === ticket) await picture?.unmute();
    } catch {
      this.#send({ kind: 'failed', ticket, reason: 'failed' });
    }
  }

  async #withdraw() {
    if (this.#onAir()) return;
    const { picture, sound } = this.#published;
    this.#published = {};
    this.#audience = audience(this.#audience, undefined, { kind: 'clear' });
    for (const publication of [picture, sound]) {
      // The captures stop on their own. This one may be on its way into another publication.
      if (publication?.track) await this.#room.localParticipant.unpublishTrack(publication.track, false).catch(() => {});
    }
  }
}

const open = (tracks: MediaStreamTrack[], opened: boolean) => tracks.forEach(track => { track.enabled = opened; });

function pick(profile: Profile, audio: boolean) {
  const options = {
    video: { frameRate: { ideal: rate(profile) }, width: { ideal: 1920 }, height: { ideal: 1080 } },
    audio: audio && { suppressLocalAudioPlayback: false, restrictOwnAudio: true },
    windowAudio: audio ? 'window' : 'exclude',
    selfBrowserSurface: 'exclude', systemAudio: 'exclude', surfaceSwitching: 'include',
  };
  return navigator.mediaDevices.getDisplayMedia(options as DisplayMediaStreamOptions);
}

const rate = (profile: Profile) => profile === 'motion' ? 60 : 30;

function encoding(video: MediaStreamTrack, profile: Profile): TrackPublishOptions {
  const fps = rate(profile);
  const { width = 0, height = 0 } = video.getSettings();
  const hd = Math.min(width, height) >= 720;
  // Chromium can stall the high HD Text encoder at startup with
  // text/detail hints. Keep resolution via degradationPreference.
  video.contentHint = hd ? 'motion' : profile;
  if (!hd && profile === 'text' && video.contentHint !== 'text') video.contentHint = 'detail';
  return {
    source: Track.Source.ScreenShare, simulcast: true, videoCodec: 'vp8', backupCodec: false,
    screenShareEncoding: { priority: 'low', maxBitrate: fps === 60 ? 6_000_000 : 4_000_000, maxFramerate: fps },
    // Budget both fallbacks together. Text retains glyphs at 5 fps.
    // Motion gives up half of each axis for more frequent updates.
    screenShareSimulcastLayers: !hd ? undefined : [
      profile === 'text'
        ? new VideoPreset(1920, 1080, 225_000, 5, 'low')
        : new VideoPreset(Math.floor(width / 2), Math.floor(height / 2), 200_000, 24, 'low'),
    ],
    degradationPreference: profile === 'text' ? 'maintain-resolution' : 'maintain-framerate',
  };
}
