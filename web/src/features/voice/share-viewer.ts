import { Track, VideoQuality, type Room, type RemoteTrackPublication } from 'livekit-client';
import { adapt, interval, type Counters, type ShareQuality } from './share-quality-machine';
import { viewing, type Viewing } from './share-view-machine';
import { VoicePlayback } from './voice-playback';

type Monitor = {
  quality: ShareQuality;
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
  #previous = new Map<string, Counters>();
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

  #apply(publication: RemoteTrackPublication, monitor: Monitor, event: Parameters<typeof adapt>[1]) {
    const previous = monitor.quality;
    monitor.quality = adapt(previous, event);
    if (previous.kind !== monitor.quality.kind) {
      publication.setVideoQuality(monitor.quality.kind === 'auto' ? VideoQuality.HIGH : VideoQuality.LOW);
    }
  }

  // Snapshot the subscription identities before the asynchronous stats read.
  sampler() {
    if (!this.#monitors.size) return;
    const selected = [...this.#monitors];
    return (reports: RTCStatsReport[]) => {
      if (!selected.some(([p, m]) => this.#monitors.get(p) === m)) return;
      const rows = new Map<string, RTCInboundRtpStreamStats>();
      for (const report of reports) report.forEach((row: RTCInboundRtpStreamStats) => {
        if (row.type === 'inbound-rtp' && row.trackIdentifier) rows.set(row.trackIdentifier, row);
      });
      const next = new Map<string, Counters>();
      const sample = (id: string) => {
        const row = rows.get(id);
        if (!row) return;
        const { timestamp, ssrc, bytesReceived, packetsReceived, packetsLost, framesDecoded } = row;
        const current = { timestamp, ssrc, bytesReceived, packetsReceived, packetsLost, framesDecoded };
        next.set(id, current);
        return interval(current, this.#previous.get(id));
      };
      let speech = false;
      this.#room.remoteParticipants.forEach(person => person.trackPublications.forEach(p => {
        if (p.source === Track.Source.Microphone && p.track && !p.isMuted &&
          (sample(p.track.mediaStreamTrack.id)?.loss ?? 0) >= 0.05) speech = true;
      }));
      for (const [publication, monitor] of selected) {
        if (this.#monitors.get(publication) !== monitor) continue;
        const id = publication.track?.mediaStreamTrack.id;
        const row = id && !publication.isMuted ? rows.get(id) : undefined;
        monitor.stats = row ? { ...sample(row.trackIdentifier), width: row.frameWidth, height: row.frameHeight } : undefined;
        this.#apply(publication, monitor, { kind: 'sample', speech, loss: monitor.stats?.loss });
      }
      this.#previous = next;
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
    if (!next.size) this.#previous.clear();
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
      if (publication.track) this.audio.attach(publication.track, id);
    }
  }

  dispose() {
    this.#state = viewing(this.#state, { kind: 'leave' });
    this.#requested.clear();
    this.#monitors.clear();
    this.#previous.clear();
    this.audio.clear();
  }
}
