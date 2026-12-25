import { seekable } from '@/lib/media/webm';
import { TransferError } from './file-transfer';
import { idle, playerTransition, type Clip, type Player, type PlayerEvent } from './player-machine';
import type { Playing } from './playing';

interface Options {
  fetch: (messageId: string, from: Exclude<Clip['from'], Blob>, signal: AbortSignal) => Promise<Blob>;
  /** The speakers that someone chose. Nothing stands for those of the system. */
  output: () => string;
  playing: Playing;
}

/** How often the place moves on, in milliseconds. */
const STEP = 50;
const speeds = [1, 1.5, 2];

/** Plays voice messages, wherever someone goes in their group meanwhile. The
 * file of one is in memory at a time. */
export class VoicePlayer {
  constructor(private readonly options: Options) {}

  #state = idle;
  #audio?: HTMLAudioElement;
  #file?: Blob;
  #address?: string;
  #transfer?: AbortController;
  #timer?: number;
  #over?: () => void;
  /** The messages whose cards are on the page. */
  readonly #cards = new Set<string>();
  readonly #listeners = new Set<() => void>();
  /** The next one plays as fast as this one. */
  speed = 1;

  getSnapshot = () => this.#state;
  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  };

  /** The message that someone hears, loads or paused. */
  get heard() {
    if (!('clip' in this.#state)) return;
    const { id, from } = this.#state.clip;
    return from instanceof Blob ? undefined : { id, at: from.at };
  }

  /** The same while its card is not on the page. One that is over waits at its
   * start, and then there is nothing to go back to. */
  get elsewhere() {
    const state = this.#state;
    const over = !('at' in state) || (state.kind === 'paused' && !state.at);
    return over || !this.heard || this.#cards.has(state.clip.id) ? undefined : state;
  }

  /** A card is on the page, until the returned function is called. */
  show = (id: string) => {
    this.#cards.add(id);
    this.#notify();
    return () => {
      this.#cards.delete(id);
      this.#notify();
    };
  };

  /** Plays it, pauses it, or gives up loading it. */
  press = (clip: Clip) => this.#step({ kind: 'press', clip, ticket: Symbol(clip.id) });
  seek = (clip: Clip, at: number) => this.#step({ kind: 'seek', clip, at, ticket: Symbol(clip.id) });
  stop = () => this.#step({ kind: 'stop' });
  /** Stops this one, if it is the one. */
  drop = (id: string) => { if ('clip' in this.#state && this.#state.clip.id === id) this.stop(); };
  faster = () => {
    this.speed = speeds[(speeds.indexOf(this.speed) + 1) % speeds.length]!;
    if (this.#audio) this.#audio.playbackRate = this.speed;
    this.#notify();
  };

  #yield = () => this.#step({ kind: 'yield' });
  #notify() { this.#listeners.forEach(listener => listener()); }

  #step(event: PlayerEvent) {
    const before = this.#state;
    const now = this.#state = playerTransition(before, event);
    if (now === before) return;
    const audio = this.#audio ??= this.#element();
    const wanted = (state: Player) => state.kind === 'loading' || state.kind === 'playing';
    if (wanted(now) && !wanted(before)) this.#over = this.options.playing.begin(this.#yield);
    if (wanted(before) && !wanted(now)) this.#over?.();
    const ticket = now.kind === 'loading' ? now.ticket : undefined;
    if (before.kind === 'loading' && before.ticket !== ticket) this.#transfer?.abort();
    const file = 'file' in now ? now.file : undefined;
    const another = file !== this.#file;
    if (another) this.#open(audio, file);
    if (now.kind === 'loading' && (before.kind !== 'loading' || before.ticket !== ticket)) {
      // Safari lets an element play later only when a press has touched it.
      audio.load();
      void this.#fetch(now);
    }
    if (another || event.kind === 'seek' || event.kind === 'ended') audio.currentTime = 'at' in now ? now.at / 1_000 : 0;
    if (before.kind === 'playing' && (another || now.kind !== 'playing')) this.#rest(audio);
    if (now.kind === 'playing' && (another || before.kind !== 'playing')) void this.#play(audio, now.file);
    this.#notify();
  }

  #element() {
    const audio = new Audio();
    audio.addEventListener('ended', () => this.#step({ kind: 'ended' }));
    audio.addEventListener('error', () => this.#step({ kind: 'foreign' }));
    // A headset, the keyboard and the browser have buttons for these too. They
    // tell of them late, so it counts only while it is still true.
    audio.addEventListener('pause', () => { if (audio.paused) this.#step({ kind: 'hold' }); });
    audio.addEventListener('play', () => { if (!audio.paused) this.#step({ kind: 'resume' }); });
    return audio;
  }

  #open(audio: HTMLAudioElement, file?: Blob) {
    if (this.#address) URL.revokeObjectURL(this.#address);
    this.#file = file;
    this.#address = file && URL.createObjectURL(file);
    if (this.#address) audio.src = this.#address;
    else {
      audio.removeAttribute('src');
      audio.load();
    }
    // A new file resets it.
    audio.playbackRate = this.speed;
  }

  async #play(audio: HTMLAudioElement, file: Blob) {
    this.#timer = window.setInterval(() => this.#step({ kind: 'time', at: audio.currentTime * 1_000 }), STEP);
    const output = this.options.output();
    const current = () => this.#state.kind === 'playing' && this.#file === file;
    try {
      if ('setSinkId' in audio && audio.sinkId !== output) await audio.setSinkId(output);
    } catch {
      // It may be private, so it does not go to other speakers.
      if (current()) this.#step({ kind: 'silent', error: 'The speakers you chose aren’t connected. Connect them, or choose others in the settings.' });
      return;
    }
    if (!current()) return;
    try {
      await audio.play();
    } catch (error) {
      if (!current()) return;
      const { name } = error as Error;
      if (name === 'NotSupportedError') this.#step({ kind: 'foreign' });
      // The browser wants another press, and then the file is there.
      else if (name !== 'AbortError') this.#step({ kind: 'hold' });
    }
  }

  #rest(audio: HTMLAudioElement) {
    audio.pause();
    window.clearInterval(this.#timer);
  }

  async #fetch({ clip: { id, from }, ticket }: Extract<Player, { kind: 'loading' }>) {
    if (from instanceof Blob) return;
    const { signal } = this.#transfer = new AbortController();
    try {
      const file = await seekable(await this.options.fetch(id, from, signal));
      this.#step({ kind: 'loaded', ticket, file });
    } catch (error) {
      this.#step({ kind: 'failed', ticket, error: (error instanceof TransferError ? error : new TransferError('unavailable')).message });
    }
  }
}
