import { Track, VideoQuality, type Room, type RemoteTrack, type RemoteTrackPublication } from 'livekit-client';
import { adapt, interval, type Counters, type ShareQuality } from './share-quality-machine';
import { viewing, type Viewing } from './share-view-machine';
import { VoicePlayback } from './voice-playback';

type Monitor = {
  quality: ShareQuality;
  previous?: { track: MediaStreamTrack; counters: Counters };
  stats?: ReturnType<typeof interval> & { width?: number; height?: number };
};

function screens(room: Room) {
  return [...room.remoteParticipants.values()].flatMap(person => {
    const publications = [...person.trackPublications.values()];
    const video = publications.find(p => p.kind === Track.Kind.Video && p.source === Track.Source.ScreenShare);
    const audio = publications.find(p => p.kind === Track.Kind.Audio && p.source === Track.Source.ScreenShareAudio);
    return video ? [{ id: video.trackSid, identity: person.identity, video, audio }] : [];
  });
}

/** Subscription effects belong to this room only. Pair at most one
 * display audio publication with each explicitly selected video. */
export class ShareViewer {
  readonly audio: VoicePlayback;
  readonly #room: Room;
  readonly #monitors = new Map<RemoteTrackPublication, Monitor>();
  #microphones = new Map<MediaStreamTrack, { period: symbol; counters: Counters }>();
  #state: Viewing = { kind: 'empty' };
  #requested = new Map<RemoteTrackPublication, string>();

  constructor(room: Room, changed: () => void) {
    this.#room = room;
    this.audio = new VoicePlayback(changed, new Map(), Track.Source.ScreenShareAudio);
  }

  get snapshot() {
    return screens(this.#room).map(({ id, identity, video, audio }) => {
      const watching = this.#requested.has(video);
      return {
        id, identity, watching, paused: video.isMuted, hasAudio: !!audio,
        track: watching ? video.videoTrack?.mediaStreamTrack : undefined,
        volume: this.audio.settings(id).volume,
        quality: this.#monitors.get(video)?.quality ?? { kind: 'auto' as const },
        stats: video.isMuted ? undefined : this.#monitors.get(video)?.stats,
      };
    });
  }

  quality(id: string, choice: 'auto' | 'saving') {
    for (const [publication, monitor] of this.#monitors) {
      if (publication.trackSid === id) this.#apply(publication, monitor, { kind: choice });
    }
  }

  volume(id: string, volume: number, deafened: boolean) {
    this.audio.update(id, { volume }, deafened);
    for (const [publication, screen] of this.#requested) {
      if (screen === id) this.#routeSound(publication, id);
    }
  }

  // Local silence takes effect immediately. Keep the subscription so
  // restoring volume can resume forwarding without replacing the sink.
  #routeSound(publication: RemoteTrackPublication, id: string) {
    if (publication.source !== Track.Source.ScreenShareAudio) return;
    const enabled = this.audio.settings(id).volume > 0;
    if (publication.isEnabled !== enabled) publication.setEnabled(enabled);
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
    const selected = [...this.#monitors].map(([publication, monitor]) => ({
      publication, monitor, track: publication.track?.mediaStreamTrack,
    }));
    return (reports: RTCStatsReport[]) => {
      if (!selected.some(({ publication, monitor }) => this.#monitors.get(publication) === monitor)) return;
      const rows = new Map<string, RTCInboundRtpStreamStats>();
      for (const report of reports) report.forEach((row: RTCInboundRtpStreamStats) => {
        if (row.type === 'inbound-rtp' && row.trackIdentifier) rows.set(row.trackIdentifier, row);
      });
      const counters = (row: RTCInboundRtpStreamStats): Counters => {
        const { timestamp, ssrc, bytesReceived, packetsReceived, packetsLost, framesDecoded } = row;
        return { timestamp, ssrc, bytesReceived, packetsReceived, packetsLost, framesDecoded };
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
        });
      }
    };
  }

  watch(id: string, enable: boolean) {
    this.#state = viewing(this.#state, enable
      ? { kind: 'watch', id, available: screens(this.#room).map(s => s.id) }
      : { kind: 'stop', id });
    this.sync();
  }

  sync() {
    const roster = screens(this.#room);
    this.#state = viewing(this.#state, { kind: 'roster', available: roster.map(s => s.id) });
    const next = new Map<RemoteTrackPublication, string>();
    for (const { video, audio, id } of roster) {
      if (this.#state.kind !== 'watching' || !this.#state.ids.includes(id)) continue;
      next.set(video, id);
      if (audio) next.set(audio, id);
    }
    if (!next.size) this.#microphones.clear();
    const previous = this.#requested;
    this.#requested = next;
    for (const [publication, id] of previous) {
      if (next.get(publication) === id) continue;
      this.#monitors.delete(publication);
      if (publication.track) this.audio.detach(publication.track);
      if (!next.has(publication)) publication.setSubscribed(false);
    }
    for (const [publication, id] of next) {
      if (!previous.has(publication)) {
        publication.setSubscribed(true);
        if (publication.kind === Track.Kind.Video) {
          this.#monitors.set(publication, { quality: { kind: 'auto' } });
          publication.setVideoQuality(VideoQuality.HIGH);
        }
      }
      this.#routeSound(publication, id);
      if (publication.track) this.audio.attach(publication.track, id);
    }
  }

  dispose() {
    this.#state = viewing(this.#state, { kind: 'leave' });
    this.#requested.clear();
    this.#monitors.clear();
    this.#microphones.clear();
    this.audio.clear();
  }
}
