import { Track, VideoQuality, type Room, type RemoteTrack, type RemoteTrackPublication } from 'livekit-client';
import { isExcludedVideoCodec } from '@/lib/webrtc/codec-capability-service';
import type { ScreenChannel } from './screen-channel';
import { adapt, interval, type Counters, type ShareQuality } from './share-quality-machine';
import { viewing, type Viewing } from './share-view-machine';
import { VoicePlayback } from './voice-playback';

type Monitor = {
  quality: ShareQuality;
  previous?: { track: MediaStreamTrack; counters: Counters };
  stats?: ReturnType<typeof interval> & { width?: number; height?: number };
};

function screens(room: Room, channel?: ScreenChannel) {
  return [...room.remoteParticipants.values()].flatMap(person => {
    const { identity } = person;
    const offer = channel?.offer(identity);
    const publications = [...person.trackPublications.values()];
    const video = publications.find(p => p.kind === Track.Kind.Video &&
      p.source === Track.Source.ScreenShare && !isExcludedVideoCodec(p.mimeType) &&
      (offer ? p.trackName === 'clarity-screen-' + offer.id : !channel || !p.trackName?.startsWith('clarity-screen-')));
    const audio = publications.find(p => p.kind === Track.Kind.Audio && p.source === Track.Source.ScreenShareAudio);
    if (!offer && !video) return [];
    const id = offer ? identity + '/' + offer.id : video!.trackSid;
    const paused = offer ? offer.kind === 'paused' : video!.isMuted;
    const hasAudio = offer ? offer.sound : !!audio && (!audio.isMuted || paused);
    return [{ id, identity, video, audio: hasAudio ? audio : undefined, paused, hasAudio }];
  });
}

/** Subscription effects belong to this room only. Pair at most one
 * display audio publication with each explicitly selected video. */
export class ShareViewer {
  readonly audio: VoicePlayback;
  screens?: ScreenChannel;
  readonly #ids = new Map<RemoteTrackPublication, string>();
  readonly #room: Room;
  readonly #monitors = new Map<RemoteTrackPublication, Monitor>();
  #microphones = new Map<MediaStreamTrack, { period: symbol; counters: Counters }>();
  #state: Viewing = { kind: 'empty' };
  // Both publications follow the selected video's pause state.
  #requested = new Map<RemoteTrackPublication, RemoteTrackPublication>();

  constructor(room: Room, changed: () => void) {
    this.#room = room;
    this.audio = new VoicePlayback(changed, new Map(), Track.Source.ScreenShareAudio);
  }

  /** What you watch comes first, in the order you chose it. */
  get snapshot() {
    const ids = this.#state.kind === 'watching' ? this.#state.ids : [];
    const place = ({ id }: { id: string }) => ids.includes(id) ? ids.indexOf(id) : ids.length;
    return screens(this.#room, this.screens).sort((a, b) => place(a) - place(b)).map(({ id, identity, video, paused, hasAudio }) => {
      const watching = ids.includes(id);
      const monitor = video && this.#monitors.get(video);
      return {
        id, identity, watching, paused, hasAudio,
        track: watching ? video?.videoTrack?.mediaStreamTrack : undefined,
        volume: this.audio.settings(id).volume,
        quality: monitor?.quality ?? { kind: 'auto' as const },
        stats: paused ? undefined : monitor?.stats,
      };
    });
  }

  quality(id: string, choice: 'auto' | 'saving') {
    for (const [publication, monitor] of this.#monitors) {
      if (this.#ids.get(publication) === id) this.#apply(publication, monitor, { kind: choice });
    }
  }

  volume(id: string, volume: number, deafened: boolean) {
    this.audio.update(id, { volume }, deafened);
    for (const [publication, video] of this.#requested) {
      if (this.#ids.get(video) === id) this.#routeSound(publication, video);
    }
  }

  // Local silence takes effect immediately. Keep the subscription so
  // restoring volume can resume forwarding without replacing the sink.
  #routeSound(publication: RemoteTrackPublication, video: RemoteTrackPublication) {
    if (publication.source !== Track.Source.ScreenShareAudio) return;
    // Video and sound mute events may arrive separately. Retire the
    // local sink before asking the relay to stop forwarding sound.
    const id = this.#ids.get(video)!;
    if (video.isMuted && publication.track) this.audio.detach(publication.track);
    const enabled = !video.isMuted && this.audio.settings(id).volume > 0;
    if (publication.isEnabled !== enabled) publication.setEnabled(enabled);
    if (!video.isMuted && publication.track) this.audio.attach(publication.track, id);
  }

  #apply(publication: RemoteTrackPublication, monitor: Monitor, event: Parameters<typeof adapt>[1]) {
    const previous = monitor.quality;
    monitor.quality = adapt(previous, event);
    if (previous.kind !== monitor.quality.kind) {
      publication.setVideoQuality(monitor.quality.kind === 'auto' ? VideoQuality.HIGH : VideoQuality.LOW);
    }
  }

  // Snapshot the subscription identities before the asynchronous stats read.
  sampler(audiblePeriod: (track: RemoteTrack) => symbol | undefined) {
    if (!this.#monitors.size) return;
    const microphones = new Map<MediaStreamTrack, symbol>();
    this.#room.remoteParticipants.forEach(person => person.trackPublications.forEach(p => {
      if (p.source !== Track.Source.Microphone || !p.track || p.isMuted) return;
      const period = audiblePeriod(p.track);
      if (period) microphones.set(p.track.mediaStreamTrack, period);
    }));
    const selected = [...this.#monitors].filter(([publication]) => !publication.isMuted).map(([publication, monitor]) => ({
      publication, monitor, track: publication.track?.mediaStreamTrack,
    }));
    return (reports: RTCStatsReport[]) => {
      if (!selected.some(({ publication, monitor }) => this.#monitors.get(publication) === monitor)) return;
      const rows = new Map<string, RTCInboundRtpStreamStats>();
      for (const report of reports) report.forEach((row: RTCInboundRtpStreamStats) => {
        if (row.type === 'inbound-rtp' && row.trackIdentifier) rows.set(row.trackIdentifier, row);
      });
      const counters = (row: RTCInboundRtpStreamStats): Counters => {
        const { timestamp, ssrc, bytesReceived, packetsReceived, packetsLost, retransmittedPacketsReceived, framesDecoded } = row;
        return { timestamp, ssrc, bytesReceived, packetsReceived, packetsLost, retransmittedPacketsReceived, framesDecoded };
      };
      const next = new Map<MediaStreamTrack, { period: symbol; counters: Counters }>();
      let speech = false;
      this.#room.remoteParticipants.forEach(person => person.trackPublications.forEach(p => {
        if (p.source !== Track.Source.Microphone || !p.track || p.isMuted) return;
        const track = p.track.mediaStreamTrack;
        const period = audiblePeriod(p.track);
        if (!period || microphones.get(track) !== period) return;
        const row = rows.get(track.id);
        if (!row) return;
        const current = counters(row);
        next.set(track, { period, counters: current });
        const prior = this.#microphones.get(track);
        if (prior?.period === period && (interval(current, prior.counters).loss ?? 0) >= 0.05) speech = true;
      }));
      this.#microphones = next;
      for (const { publication, monitor, track } of selected) {
        if (this.#monitors.get(publication) !== monitor) continue;
        const row = track && track === publication.track?.mediaStreamTrack && !publication.isMuted
          ? rows.get(track.id) : undefined;
        if (track && row) {
          const current = counters(row);
          const prior = monitor.previous;
          const rates = interval(current, prior?.track === track ? prior.counters : undefined);
          monitor.stats = { ...rates, width: row.frameWidth, height: row.frameHeight };
          monitor.previous = { track, counters: current };
        } else {
          monitor.previous = undefined;
          monitor.stats = undefined;
        }
        this.#apply(publication, monitor, {
          kind: 'sample', speech, loss: monitor.stats?.loss, decoded: monitor.stats?.decoded,
          quiet: monitor.stats?.quiet,
        });
      }
    };
  }

  watch(id: string, enable: boolean, instead?: string) {
    const before = this.#state;
    this.#state = viewing(this.#state, enable
      ? { kind: 'watch', id, instead, available: screens(this.#room, this.screens).map(s => s.id) }
      : { kind: 'stop', id });
    this.sync(before);
  }

  sync(before = this.#state) {
    const roster = screens(this.#room, this.screens);
    this.#state = viewing(this.#state, { kind: 'roster', available: roster.map(s => s.id) });
    if (before !== this.#state) this.screens?.select(this.#state.kind === 'watching' ? this.#state.ids : []);
    const next = new Map<RemoteTrackPublication, RemoteTrackPublication>();
    for (const { video, audio, id } of roster) {
      if (!video || this.#state.kind !== 'watching' || !this.#state.ids.includes(id)) continue;
      this.#ids.set(video, id);
      next.set(video, video);
      if (audio) next.set(audio, video);
      const monitor = this.#monitors.get(video);
      if (video.isMuted && monitor) {
        // Invalidate in-flight reads even if the same track resumes
        // before getStats resolves. Keep manual quality and any cap.
        this.#monitors.set(video, { quality: adapt(monitor.quality, { kind: 'sample', speech: false }) });
      }
    }
    if (![...next.values()].some(video => !video.isMuted)) this.#microphones.clear();
    const previous = this.#requested;
    this.#requested = next;
    for (const [publication, video] of previous) {
      if (next.get(publication) === video) continue;
      this.#monitors.delete(publication);
      this.#ids.delete(publication);
      if (publication.track) this.audio.detach(publication.track);
      if (!next.has(publication)) publication.setSubscribed(false);
    }
    for (const [publication, video] of next) {
      if (!previous.has(publication)) {
        publication.setSubscribed(true);
        if (publication.kind === Track.Kind.Video) {
          this.#monitors.set(publication, { quality: { kind: 'auto' } });
          publication.setVideoQuality(VideoQuality.HIGH);
        }
      }
      this.#routeSound(publication, video);
    }
  }

  dispose() {
    this.#state = viewing(this.#state, { kind: 'leave' });
    this.#requested.clear();
    this.#monitors.clear();
    this.#ids.clear();
    this.#microphones.clear();
    this.audio.clear();
  }
}
