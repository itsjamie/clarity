import { Track, type RemoteTrack } from 'livekit-client';

export type Settings = { volume: number; locallyMuted: boolean };
// Groups hold at most 32 members. Keep spare room for membership churn.
const MAX_SETTINGS = 64;
type Sink = { audio: HTMLAudioElement; identity: string; attempt?: symbol; blocked: boolean };

/** Each mixer accepts one audio source. Sinks stay silent until routed to the chosen output. */
export class VoicePlayback {
  readonly #source: Track.Source;
  readonly #settings: Map<string, Settings>;
  readonly #sinks = new Map<RemoteTrack, Sink>();
  readonly #changed: () => void;
  output = '';

  constructor(changed: () => void, settings = new Map<string, Settings>(), source = Track.Source.Microphone) {
    this.#source = source;
    this.#changed = changed;
    this.#settings = settings;
  }

  settings(identity: string): Settings {
    return this.#settings.get(identity) ?? { volume: 100, locallyMuted: false };
  }

  get blocked() {
    return [...this.#sinks.values()].some((sink) => sink.blocked);
  }

  update(identity: string, change: Partial<Settings>, deafened: boolean) {
    const next = { ...this.settings(identity), ...change };
    this.#settings.delete(identity);
    if (this.#settings.size >= MAX_SETTINGS) {
      const playing = new Set([...this.#sinks.values()].map((sink) => sink.identity));
      const oldest = [...this.#settings.keys()].find((key) => !playing.has(key));
      if (oldest === undefined) return;
      this.#settings.delete(oldest);
    }
    this.#settings.set(identity, next);
    this.sync(deafened);
  }

  sync(deafened: boolean) {
    for (const { audio, identity, blocked } of this.#sinks.values()) {
      const { locallyMuted, volume } = this.settings(identity);
      audio.volume = volume / 100;
      audio.muted = deafened || locallyMuted || blocked || !volume;
    }
  }

  attach(track: RemoteTrack, identity: string) {
    if (track.kind !== Track.Kind.Audio || track.source !== this.#source ||
        this.#sinks.has(track)) return;
    const audio = new Audio();
    audio.muted = true;
    audio.srcObject = new MediaStream([track.mediaStreamTrack]);
    const sink = { audio, identity, blocked: true };
    this.#sinks.set(track, sink);
    void this.#play(sink);
  }

  detach(track: RemoteTrack) {
    const sink = this.#sinks.get(track);
    if (!sink) return;
    sink.attempt = undefined;
    sink.audio.muted = true;
    sink.audio.pause();
    sink.audio.srcObject = null;
    this.#sinks.delete(track);
  }

  clear() {
    for (const track of this.#sinks.keys()) this.detach(track);
  }

  resumePaused() {
    for (const sink of this.#sinks.values()) {
      if (sink.audio.paused && !sink.blocked) void this.#play(sink);
    }
  }

  resume() {
    for (const sink of this.#sinks.values()) void this.#play(sink);
  }

  selectOutput(id: string) {
    this.output = id;
    // A previous setSinkId cannot be cancelled. Replace the element so a
    // late completion cannot route audio back to the previous speakers.
    for (const [track, { identity }] of [...this.#sinks]) {
      this.detach(track);
      this.attach(track, identity);
    }
  }

  async #play(sink: Sink) {
    const attempt = Symbol();
    sink.attempt = attempt;
    sink.blocked = true;
    sink.audio.muted = true;
    try {
      if (this.output || sink.audio.sinkId) await sink.audio.setSinkId(this.output);
      if (sink.attempt !== attempt) return;
      sink.blocked = false;
      this.#changed();
      await sink.audio.play();
    } catch {
      if (sink.attempt !== attempt) return;
      sink.blocked = true;
      this.#changed();
    }
  }
}
