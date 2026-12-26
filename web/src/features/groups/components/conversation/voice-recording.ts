import type { ReplyTarget } from '@/generated/protocol';
import { barsOf, levelOf, PIECE } from '@/lib/media/bars';
import { microphoneProblem, mono, openMicrophone } from '@/lib/media/microphone';
import { indexed } from '@/lib/media/webm';
import type { PickEvent } from '../../session/file-machine';
import type { Playing } from '../../session/playing';
import { recordingTransition, type Cut, type Recording, type RecordingEvent } from './recording-machine';

const FORMAT = 'audio/webm;codecs=opus';
/** How long the microphone stays open after a press, in milliseconds. A packet
 * of sound has up to 60 ms, and a wireless microphone is late as well. */
const TAIL = 200;
/** What the index adds to a file of ten minutes, and the sound that is not in it yet. */
const ROOM = 48 * 1024;

const cuts: Record<Cut, string> = {
  full: 'That’s as long as a voice message can be, so the recording stopped.',
  lost: 'Your microphone was disconnected, so the recording stopped.',
  left: 'The recording stopped when you left.',
  played: 'The recording stopped when you played something.',
};

/** Whether this browser can record what every app can play. */
export const recordsVoice = () => typeof MediaRecorder !== 'undefined' && MediaRecorder.isTypeSupported(FORMAT) && !!navigator.mediaDevices?.getUserMedia;

interface Options {
  nonce: string;
  /** The microphone and the cleanup that someone chose. */
  microphone: { input: string; processing: MediaTrackConstraints };
  playing: Playing;
  /** The most bytes that the server takes. */
  most: number;
  /** What becomes of the place in the draft. With `send` it goes out at once. */
  done: (result: PickEvent, send?: { replyTo?: ReplyTarget }) => void;
}

/** Records the microphone, for as long as the red dot is on the screen. */
export class VoiceRecording {
  constructor(private readonly options: Options) {}

  #state: Recording = { kind: 'opening' };
  /** The recorder on the page. */
  #row?: Element;
  #begun = false;
  #recorder?: MediaRecorder;
  #hear?: (round: (pieces: number) => number) => void;
  /** Aborted once the microphone is closed. It never opens again. */
  readonly #closed = new AbortController();
  readonly #listeners = new Set<() => void>();

  getSnapshot = () => this.#state;
  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  };

  /** Opens the microphone. The returned function says that the recorder is gone
   * from the page. */
  show = (row: Element) => {
    this.#row = row;
    if (!this.#begun) void this.#open();
    this.#begun = true;
    return () => {
      this.#row = undefined;
      // In development React leaves and enters again at once.
      queueMicrotask(() => { if (!this.#row) this.#leave(); });
    };
  };

  stop = () => this.#step({ kind: 'stop' });
  send = (replyTo?: ReplyTarget) => this.#step({ kind: 'send', replyTo });

  #step(event: RecordingEvent) {
    const before = this.#state;
    this.#state = recordingTransition(before, event);
    if (this.#state === before) return;
    if (this.#state.kind === 'ending' && before.kind === 'recording') window.setTimeout(this.#close, TAIL);
    this.#listeners.forEach(listener => listener());
  }

  /** Whether nobody can see the red dot, which stands beside the time. Another
   * tab hides it, and so does whatever lies over it or takes its place. While a
   * phone turns, nothing at all may be there for a moment. */
  get #covered() {
    const dot = this.#row?.querySelector('[role="timer"]') ?? this.#row;
    if (!dot || document.hidden) return true;
    const { left, top, width, height } = dot.getBoundingClientRect();
    const there = document.elementFromPoint(left + width / 2, top + height / 2);
    return !!there && !this.#row!.contains(there);
  }

  /** What was said until now is kept, and not a word more. */
  #leave = (cut: Cut = 'left') => {
    const nothing = this.#state.kind === 'opening';
    this.#step({ kind: 'stop', cut });
    this.#close();
    if (nothing) this.options.done({ kind: 'cancel' });
  };

  #close = () => {
    if (this.#closed.signal.aborted) return;
    this.#hear?.(Math.ceil);
    if (this.#recorder?.state === 'recording') this.#recorder.stop();
    this.#closed.abort();
  };

  async #open() {
    const { signal } = this.#closed;
    window.addEventListener('pagehide', () => this.#leave(), { signal });
    // The question of a phone about the microphone may hide the page too.
    document.addEventListener('visibilitychange', () => { if (this.#covered && this.#state.kind !== 'opening') this.#leave(); }, { signal });
    const { microphone, playing, nonce, done } = this.options;
    try {
      const context = new AudioContext();
      signal.addEventListener('abort', () => void context.close().catch(() => undefined));
      // Without it the bars stay flat, and the recording is as good.
      void context.resume().catch(() => undefined);
      const stream = await openMicrophone(microphone);
      const release = () => stream.getTracks().forEach(track => track.stop());
      if (!signal.aborted && this.#covered) this.#leave();
      if (signal.aborted) return release();
      signal.addEventListener('abort', release);
      // The microphone would hear whatever plays from now on.
      signal.addEventListener('abort', playing.begin(() => this.#leave('played')));
      this.#record(mono(stream, context));
      // A microphone that is gone ends the recorder, but not one that gets the mix.
      stream.getTracks().forEach(track => track.addEventListener('ended', this.#close));
      this.#measure(context, stream);
      // A phone that turns its screen off would end it.
      void navigator.wakeLock?.request('screen').then(lock => {
        if (signal.aborted) void lock.release();
        else signal.addEventListener('abort', () => void lock.release());
      }, () => undefined);
    } catch (error) {
      if (signal.aborted) return;
      this.#step({ kind: 'over' });
      this.#close();
      done({ kind: 'refuse', nonce, error: microphoneProblem(error, !!microphone.input) });
    }
  }

  #record(stream: MediaStream) {
    const recorder = this.#recorder = new MediaRecorder(stream, { mimeType: FORMAT, audioBitsPerSecond: 32_000 });
    const parts: Blob[] = [];
    let size = 0;
    recorder.addEventListener('dataavailable', ({ data }) => {
      parts.push(data);
      size += data.size;
      if (size > this.options.most - ROOM) this.#step({ kind: 'stop', cut: 'full' });
    });
    // If nobody stopped it, the microphone is gone.
    recorder.addEventListener('stop', () => {
      this.#step({ kind: 'stop', cut: 'lost' });
      this.#close();
      void this.#deliver(new Blob(parts, { type: 'audio/webm' }));
    });
    recorder.start(1_000);
    this.#step({ kind: 'opened' });
  }

  #measure(context: AudioContext, stream: MediaStream) {
    const { signal } = this.#closed;
    const analyser = context.createAnalyser();
    const piece = context.sampleRate * PIECE / 1_000;
    analyser.fftSize = 2 ** Math.ceil(Math.log2(piece));
    const samples = new Float32Array(analyser.fftSize);
    const source = context.createMediaStreamSource(stream);
    source.connect(analyser);
    const start = performance.now();
    const hear = this.#hear = (round: (pieces: number) => number) => {
      analyser.getFloatTimeDomainData(samples);
      this.#step({ kind: 'heard', pieces: round((performance.now() - start) / PIECE), level: levelOf(samples.subarray(-piece)) });
    };
    const timer = window.setInterval(() => {
      if (this.#covered) this.#leave();
      else hear(Math.floor);
    }, PIECE);
    signal.addEventListener('abort', () => {
      window.clearInterval(timer);
      source.disconnect();
    });
  }

  async #deliver(raw: Blob) {
    const better = await indexed(raw).catch(() => undefined);
    const state = this.#state;
    if (state.kind !== 'ending') return;
    const { levels, cut, send } = state;
    const { nonce, done } = this.options;
    const milliseconds = better?.milliseconds ?? levels.length * PIECE;
    this.#step({ kind: 'over' });
    if (!raw.size || !milliseconds) return done({ kind: 'refuse', nonce, error: 'Nothing was recorded. Try again.' });
    const file = new File([better?.file ?? raw], 'Voice message.webm', { type: 'audio/webm' });
    done({ kind: 'select', nonce, file, media: { kind: 'voice', milliseconds, waveform: barsOf(levels), recorded: true, ...(cut && { note: cuts[cut] }) } }, send);
  }
}
