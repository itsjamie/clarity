import { Track, type Room, type RemoteTrackPublication } from 'livekit-client';
import { viewing, type Viewing } from './share-view-machine';
import { VoicePlayback } from './voice-playback';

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
      };
    });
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
    const previous = this.#requested;
    this.#requested = next;
    for (const [publication, id] of previous) {
      if (next.get(publication) === id) continue;
      if (publication.track) this.audio.detach(publication.track);
      if (!next.has(publication)) publication.setSubscribed(false);
    }
    for (const [publication, id] of next) {
      if (!previous.has(publication)) publication.setSubscribed(true);
      if (publication.track) this.audio.attach(publication.track, id);
    }
  }

  dispose() {
    this.#state = viewing(this.#state, { kind: 'leave' });
    this.#requested.clear();
    this.audio.clear();
  }
}
