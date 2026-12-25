import { mono } from './microphone';

/** Two minutes of this fit into 50 MB. */
const BITS = { videoBitsPerSecond: 3_000_000, audioBitsPerSecond: 128_000 };
const LONGEST = 2 * 60_000;
/** How often the size is looked at. Noise on the whole screen makes ten times
 * as much as the recorder is told to, and then a part has two megabytes. */
const PART = 250;
/** For what is still to come after such a look, and for the index. */
const ROOM = 3 * 1024 * 1024;
/** How long the recorder may take to hand out the end. */
const PATIENCE = 10_000;

/** Why a recording ended that nobody stopped: it is as long or as large as one
 * can be, or the microphone is gone. */
export type Cut = 'long' | 'large' | 'voice';

/** What the recorder makes. Firefox makes nothing at all, and never ends, when
 * this names a sound that is not there. */
const format = (sound: boolean) => typeof MediaRecorder === 'undefined' ? undefined
  : ['vp9', 'vp8'].map(codec => `video/webm;codecs=${codec}${sound ? ',opus' : ''}`).find(type => MediaRecorder.isTypeSupported(type));

/** Whether this browser can record a screen that every app can play. Phones
 * cannot. A server that takes only small files has no room for it. */
export const filmsScreen = (most: number) => most > 4 * ROOM && typeof navigator.mediaDevices?.getDisplayMedia === 'function' && !!format(true);

/** Asks which screen, window or tab, as the browser does it, and for its sound. */
export function openScreen(calling: boolean) {
  const { restrictOwnAudio }: MediaTrackSupportedConstraints & { restrictOwnAudio?: boolean } = navigator.mediaDevices.getSupportedConstraints();
  const options = {
    video: { width: { max: 1920 }, height: { max: 1080 }, frameRate: { max: 30 } },
    audio: { suppressLocalAudioPlayback: false, restrictOwnAudio: true },
    windowAudio: 'window', selfBrowserSurface: 'exclude', surfaceSwitching: 'include',
    // The others in a call do not know about it, so their voices stay out. A
    // call can also begin later, and an older browser would record that.
    systemAudio: calling || !restrictOwnAudio ? 'exclude' : 'include',
  };
  return navigator.mediaDevices.getDisplayMedia(options as DisplayMediaStreamOptions);
}

/** Records a screen with its sound, and a voice with both. It ends with the
 * returned function, when the browser stops the screen, or by itself, and tells
 * that once and right away, so that the owner closes the streams. The film
 * follows as soon as the recorder has handed out everything. */
export function filmScreen(screen: MediaStream, voice: MediaStream | undefined, most: number, tell: (film: Promise<Blob>, milliseconds: number, cut?: Cut) => void) {
  const [picture] = screen.getVideoTracks();
  const mixer = voice && new AudioContext();
  const sound = mixer ? mix(mixer, [screen, mono(voice, mixer)]) : screen;
  const heard = sound.getAudioTracks();
  const recorder = new MediaRecorder(new MediaStream([picture!, ...heard]), { mimeType: format(heard.length > 0), ...BITS });
  const parts: Blob[] = [];
  let size = 0;
  let over = false;
  let finish = () => {};
  const film = new Promise<Blob>(resolve => {
    finish = () => {
      clearTimeout(timer);
      void mixer?.close();
      resolve(new Blob(parts, { type: 'video/webm' }));
    };
  });
  const stop = (cut?: Cut) => {
    if (over) return;
    over = true;
    clearTimeout(timer);
    timer = setTimeout(finish, PATIENCE);
    if (recorder.state !== 'inactive') recorder.stop();
    tell(film, passed(), cut);
  };
  const start = performance.now();
  const passed = () => Math.min(LONGEST, Math.round(performance.now() - start));
  // Parts come only while something moves, and a timer is late behind another window.
  let timer = setTimeout(() => stop('long'), LONGEST);
  recorder.addEventListener('dataavailable', ({ data }) => {
    parts.push(data);
    size += data.size;
    if (passed() === LONGEST) stop('long');
    else if (size > most - ROOM) stop('large');
  });
  recorder.addEventListener('stop', () => {
    stop();
    finish();
  }, { once: true });
  picture!.addEventListener('ended', () => stop());
  voice?.getAudioTracks()[0]?.addEventListener('ended', () => stop('voice'));
  recorder.start(PART);
  return () => stop();
}

function mix(mixer: AudioContext, sources: MediaStream[]) {
  const all = mixer.createMediaStreamDestination();
  for (const source of sources) if (source.getAudioTracks().length) mixer.createMediaStreamSource(source).connect(all);
  return all.stream;
}
