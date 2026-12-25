import { captureProblem } from '@/lib/media/capture-problem';
import { microphoneProblem, openMicrophone } from '@/lib/media/microphone';
import { filmScreen, openScreen, type Cut } from '@/lib/media/screen-film';
import type { Conversation } from './channel-machine';
import type { Choice, PickEvent } from './file-machine';
import type { GroupMedia } from './group-media';
import { readVideo } from './read-video';
import { holds, nothing, screenRecordingTransition, type ScreenRecordingEvent } from './screen-recording-machine';

const cuts: Record<Cut, string> = {
  long: 'That’s as long as a recording can be, so it stopped.',
  large: 'That’s as large as a recording can be, so it stopped.',
  voice: 'Your microphone was disconnected, so the recording stopped.',
};

interface Options {
  /** The call, and the microphone and cleanup that someone chose for calls. */
  media: Pick<GroupMedia, 'preferences' | 'getSnapshot'>;
  /** The most bytes that the server takes in a conversation. */
  most: (at: Conversation) => number;
  /** Changes the file in the draft of a conversation. */
  tell: (at: Conversation, event: PickEvent) => void;
}

/** The devices and the place in a draft that go with a recording of the screen. */
export class ScreenRecorder {
  #state = nothing;
  #screen?: MediaStream;
  #microphone?: MediaStream;
  #end?: () => void;
  readonly #listeners = new Set<() => void>();

  constructor(private readonly options: Options) {
    // Also a page that may come back takes everything with it.
    window.addEventListener('pagehide', this.forget);
  }

  getSnapshot = () => this.#state;
  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  };

  /** False for an event that means nothing anymore. */
  #step(event: ScreenRecordingEvent) {
    const before = this.#state;
    const after = this.#state = screenRecordingTransition(before, event);
    if (after === before) return false;
    const { place: had } = holds(before);
    const { screen, microphone, place } = holds(after);
    if (!screen) {
      this.#end?.();
      this.#screen = this.#end = close(this.#screen);
    }
    if (!microphone) this.#microphone = close(this.#microphone);
    if (had?.nonce !== place?.nonce) {
      if (had) this.options.tell(had.at, { kind: 'release', nonce: had.nonce });
      if (place) this.options.tell(place.at, { kind: 'record', of: 'video', nonce: place.nonce });
    }
    this.#listeners.forEach(listener => listener());
    return true;
  }

  ask = (at: Conversation) => this.#step({ kind: 'ask', at });
  leave = () => this.#step({ kind: 'leave' });
  stop = () => this.#end?.();
  /** Closes everything and drops the recording. */
  forget = () => this.#step({ kind: 'forget' });

  /** Asks again, with the microphone as it was. */
  again = () => {
    const before = this.#state;
    this.#step({ kind: 'again' });
    if (before.kind === 'look' && before.film.media.microphone) void this.include(true);
  };

  /** Puts the recording into the message box of its conversation. */
  keep = () => {
    if (this.#state.kind !== 'look') return;
    const { at, film: { nonce, file, media } } = this.#state;
    this.options.tell(at, { kind: 'select', nonce, file, media });
    this.leave();
  };

  /** Takes it out again, to look at it. */
  show = (at: Conversation, { file, nonce, media }: Choice) => {
    if (media) this.#step({ kind: 'show', at, film: { file, nonce, media } });
  };

  /** Turns the microphone on or off for the next recording. */
  include = async (on: boolean) => {
    const ticket = on ? Symbol() : undefined;
    if (!this.#step({ kind: 'microphone', ticket }) || !ticket) return;
    const { preferences } = this.options.media;
    const refuse = (error: unknown) => this.#step({ kind: 'refused', ticket, problem: microphoneProblem(error, !!preferences.input) });
    try {
      const stream = await openMicrophone(preferences);
      if (!this.#step({ kind: 'opened', ticket })) return void close(stream);
      this.#microphone = stream;
      stream.getAudioTracks()[0]?.addEventListener('ended', refuse);
    } catch (error) {
      refuse(error);
    }
  };

  /** Lets the browser ask which screen, and records it. */
  choose = async () => {
    const nonce = crypto.randomUUID();
    if (!this.#step({ kind: 'choose', nonce })) return;
    const { media, most } = this.options;
    let screen: MediaStream | undefined;
    try {
      screen = await openScreen(!!media.getSnapshot());
      const state = this.#state;
      if (state.kind === 'choosing' && state.nonce === nonce) {
        this.#end = filmScreen(screen, this.#microphone, most(state.at), (...result) => void this.#finish(nonce, state.microphone.kind === 'on', ...result));
        // The others in a call do not hear what is said for the recording.
        if (this.#microphone) media.getSnapshot()?.engine.mute(true);
        this.#screen = screen;
        this.#step({ kind: 'begun', nonce, now: Date.now() });
        return;
      }
    } catch (error) {
      const problem = captureProblem(error);
      this.#step(problem ? { kind: 'failed', nonce, problem: problem === 'blocked'
        ? 'Your computer blocks screen recording for this browser. Allow it in the system settings, then try again.'
        : 'Your screen couldn’t be recorded. Try again, or choose another window or screen.' } : { kind: 'dismissed', nonce });
    }
    close(screen);
  };

  async #finish(nonce: string, microphone: boolean, film: Promise<Blob>, milliseconds: number, cut?: Cut) {
    if (!this.#step({ kind: 'stop', nonce })) return;
    const raw = await film;
    const video = raw.size ? await readVideo(raw, 'Screen recording.webm', milliseconds) : undefined;
    if (!video) return this.#step({ kind: 'failed', nonce, problem: 'Nothing was recorded. Try again.' });
    const { file, media } = video;
    return this.#step({ kind: 'finished', film: { nonce, file, media: { ...media, recorded: true, microphone, ...(cut && { note: cuts[cut] }) } } });
  }
}

function close(stream?: MediaStream) {
  stream?.getTracks().forEach(track => track.stop());
  return undefined;
}
