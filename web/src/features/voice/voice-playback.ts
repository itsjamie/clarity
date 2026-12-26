import { Track, type RemoteTrack } from 'livekit-client';
import { observeVoice } from './voice-level';
import { outputRoute, transition, type Playback } from './voice-playback-machine';

export type Settings = { volume: number; locallyMuted: boolean };
export type PlaybackTrack = Pick<RemoteTrack, 'mediaStreamTrack' | 'source' | 'kind'> & Partial<Pick<RemoteTrack, 'receiver'>>;
// Groups hold at most 32 members. Keep spare room for membership churn.
const MAX_SETTINGS = 64;
type Sink = {
  audio: HTMLAudioElement; identity: string; state: Playback; period: symbol;
  meter?: ReturnType<typeof observeVoice>;
};

function playing(sink: Sink, track: MediaStreamTrack) {
  return sink.state.kind === 'playing' && !sink.audio.muted && !sink.audio.paused &&
    track?.readyState !== 'ended' && !track?.muted && track?.enabled !== false;
}

/** Each mixer accepts one audio source. Sinks stay silent until routed to the chosen output. */
export class VoicePlayback {
  readonly #source: Track.Source;
  readonly #settings: Map<string, Settings>;
  readonly #volumeFor: (identity: string) => number;
  readonly #sinks = new Map<PlaybackTrack, Sink>();
  readonly #changed: () => void;
  #route = outputRoute('');

  get output() { return this.#route.id; }

  constructor(changed: () => void, settings = new Map<string, Settings>(), source = Track.Source.Microphone,
    volumeFor: (identity: string) => number = () => 100) {
    this.#source = source;
    this.#changed = changed;
    this.#settings = settings;
    this.#volumeFor = volumeFor;
  }

  settings(identity: string): Settings {
    return this.#settings.get(identity) ?? { volume: this.#volumeFor(identity), locallyMuted: false };
  }

  get blocked() {
    return [...this.#sinks.values()].some((sink) => sink.state.kind === 'blocked');
  }

  /** No remote speaking ring until a microphone actually reaches this listener. */
  speaking(identity: string, fallback: boolean): boolean {
    for (const [track, sink] of this.#sinks) {
      if (sink.identity !== identity || !playing(sink, track.mediaStreamTrack)) continue;
      if (sink.meter?.speaking(fallback) ?? fallback) return true;
    }
    return false;
  }

  /** Identify uninterrupted playback even if a mute and resume both
   * happen between stats reads. A new sink always owns a new period. */
  audiblePeriod(track: PlaybackTrack) {
    const sink = this.#sinks.get(track);
    return sink && !sink.audio.muted && !sink.audio.paused && this.settings(sink.identity).volume > 0
      ? sink.period : undefined;
  }

  interrupt(track: PlaybackTrack) {
    const sink = this.#sinks.get(track);
    if (sink) {
      sink.period = Symbol();
      sink.meter?.reset();
    }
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
    for (const sink of this.#sinks.values()) {
      const { audio, identity, state } = sink;
      const { locallyMuted, volume } = this.settings(identity);
      audio.volume = volume / 100;
      const muted = deafened || locallyMuted || !volume ||
        (state.kind !== 'starting' && state.kind !== 'playing');
      if (muted !== audio.muted) {
        if (muted) sink.period = Symbol();
        sink.meter?.reset();
      }
      audio.muted = muted;
    }
  }

  attach(track: PlaybackTrack, identity: string) {
    if (track.kind !== Track.Kind.Audio || track.source !== this.#source ||
        this.#sinks.has(track)) return;
    const audio = new Audio();
    audio.muted = true;
    if (this.#route.kind === 'missing') {
      this.#sinks.set(track, { audio, identity, state: { kind: 'waiting' }, period: Symbol() });
      return;
    }
    audio.srcObject = new MediaStream([track.mediaStreamTrack]);
    const ticket = Symbol();
    const sink: Sink = { audio, identity, state: { kind: 'routing', ticket }, period: ticket };
    const current = () => this.#sinks.get(track) === sink;
    if (this.#source === Track.Source.Microphone && track.receiver?.getSynchronizationSources) {
      sink.meter = observeVoice(track.receiver, () => playing(sink, track.mediaStreamTrack),
        () => { if (current()) this.#changed(); });
    }
    audio.onpause = () => {
      if (!current()) return;
      sink.period = Symbol();
      sink.meter?.reset();
      this.#changed();
    };
    audio.onplaying = () => { if (current() && sink.state.kind === 'playing') this.#changed(); };
    this.#sinks.set(track, sink);
    void this.#play(sink, ticket);
  }

  detach(track: PlaybackTrack) {
    const sink = this.#sinks.get(track);
    if (!sink) return;
    sink.state = transition(sink.state, { kind: 'detach' });
    sink.audio.muted = true;
    sink.meter?.stop();
    sink.audio.onpause = null;
    sink.audio.onplaying = null;
    sink.audio.pause();
    sink.audio.srcObject = null;
    this.#sinks.delete(track);
  }

  clear() {
    for (const track of this.#sinks.keys()) this.detach(track);
  }

  resumePaused() {
    for (const sink of this.#sinks.values()) {
      if (sink.audio.paused) this.#restart(sink, 'paused');
    }
  }

  resume() {
    for (const sink of this.#sinks.values()) this.#restart(sink, 'retry');
  }

  #restart(sink: Sink, kind: 'paused' | 'retry') {
    const ticket = Symbol();
    const next = transition(sink.state, { kind, ticket });
    if (next === sink.state) return;
    sink.state = next;
    sink.period = ticket;
    void this.#play(sink, ticket);
    if (kind === 'retry' && sink.state === next) this.#changed();
  }

  selectOutput(id: string, devices?: readonly MediaDeviceInfo[]) {
    const route = outputRoute(id, devices);
    if (route.id === this.#route.id && route.kind === this.#route.kind) return;
    this.#route = route;
    // A previous setSinkId cannot be cancelled. Replace the element so a
    // late completion cannot route audio back to the previous speakers.
    const previous = [...this.#sinks];
    this.clear();
    for (const [track, { identity }] of previous) this.attach(track, identity);
  }

  async #play(sink: Sink, ticket: symbol) {
    sink.audio.muted = true;
    try {
      if (this.output !== (sink.audio.sinkId ?? '')) await sink.audio.setSinkId(this.output);
      const next = transition(sink.state, { kind: 'routed', ticket });
      if (next === sink.state) return;
      sink.state = next;
      this.#changed();
      if (sink.state !== next) return;
      await sink.audio.play();
      const started = transition(sink.state, { kind: 'started', ticket });
      if (started === sink.state) return;
      sink.state = started;
      sink.meter?.reset();
      this.#changed();
    } catch {
      const next = transition(sink.state, { kind: 'failed', ticket });
      if (next === sink.state) return;
      sink.state = next;
      this.#changed();
    }
  }
}
