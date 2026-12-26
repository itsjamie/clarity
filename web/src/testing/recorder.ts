/** The sound or the picture of a device, until the end of the test. */
class Track extends EventTarget {
  readyState: MediaStreamTrackState = 'live';
  constructor(readonly kind: 'audio' | 'video' = 'audio', private readonly channelCount = 1) { super(); }
  getSettings = () => ({ channelCount: this.channelCount });
  stop = () => { this.readyState = 'ended'; };
  /** Someone pulls the plug, or stops it in the browser. */
  end() {
    this.stop();
    this.dispatchEvent(new Event('ended'));
  }
}

class Stream {
  constructor(private readonly tracks: Track[]) {}
  getTracks = () => this.tracks;
  getAudioTracks = () => this.tracks.filter(({ kind }) => kind === 'audio');
  getVideoTracks = () => this.tracks.filter(({ kind }) => kind === 'video');
}

/** Records nothing, like a browser does it: the last sound and the end come
 * after it was told to stop. */
class Recorder extends EventTarget {
  static readonly all: Recorder[] = [];
  static isTypeSupported = (type: string) => ['audio/webm;codecs=opus', 'video/webm;codecs=vp8,opus', 'video/webm;codecs=vp8'].includes(type);
  state: RecordingState = 'inactive';
  /** How many milliseconds each part has. */
  part = 0;
  constructor(readonly stream: Stream, readonly options: MediaRecorderOptions) {
    super();
    Recorder.all.push(this);
  }

  start(part: number) {
    this.state = 'recording';
    this.part = part;
  }

  stop() {
    this.state = 'inactive';
    queueMicrotask(() => {
      this.give(1_000);
      this.dispatchEvent(new Event('stop'));
    });
  }

  /** So many bytes of sound are ready. */
  give(size: number) { this.dispatchEvent(Object.assign(new Event('dataavailable'), { data: new Blob([new Uint8Array(size)]) })); }
}

/** Makes this a browser that can record. Its microphones are always as loud. */
export function stubMicrophone({ channels = 1 } = {}) {
  Recorder.all.length = 0;
  const tracks: Track[] = [];
  const open = () => {
    const track = new Track('audio', channels);
    tracks.push(track);
    return Promise.resolve(new Stream([track]));
  };
  const getUserMedia = vi.fn<(wanted: MediaStreamConstraints) => ReturnType<typeof open>>(open);
  const contexts = { open: 0 };
  vi.stubGlobal('MediaRecorder', Recorder);
  vi.stubGlobal('MediaStream', Stream);
  vi.stubGlobal('AudioContext', class {
    sampleRate = 48_000;
    constructor() { contexts.open++; }
    resume() { return Promise.resolve(); }
    close() {
      contexts.open--;
      return Promise.resolve();
    }
    createAnalyser() { return { fftSize: 2048, getFloatTimeDomainData: (samples: Float32Array) => samples.fill(0.1) }; }
    createMediaStreamSource() { return { connect: () => {}, disconnect: () => {} }; }
    createMediaStreamDestination() { return { stream: new Stream([new Track()]) }; }
  });
  vi.stubGlobal('MediaStreamAudioDestinationNode', class {
    readonly stream;
    constructor(_: unknown, { channelCount }: AudioNodeOptions) { this.stream = { channelCount }; }
  });
  Object.defineProperty(navigator, 'mediaDevices', { configurable: true, value: { getUserMedia } });
  onTestFinished(() => {
    Reflect.deleteProperty(navigator, 'mediaDevices');
    vi.unstubAllGlobals();
  });
  return {
    getUserMedia, open, tracks, contexts,
    get recorder() { return Recorder.all.at(-1)!; },
    /** Whether anything still listens. */
    get listens() { return contexts.open > 0 || tracks.some(({ readyState }) => readyState === 'live'); },
  };
}

/** Makes this a browser that can record screens too, with their sound. */
export function stubScreen({ silent = false, restrictOwnAudio = true } = {}) {
  const microphone = stubMicrophone();
  const screens: Stream[] = [];
  const show = () => {
    const screen = new Stream(silent ? [new Track('video')] : [new Track('video'), new Track()]);
    screens.push(screen);
    return Promise.resolve(screen);
  };
  const getDisplayMedia = vi.fn<(wanted: DisplayMediaStreamOptions) => ReturnType<typeof show>>(show);
  Object.assign(navigator.mediaDevices, { getDisplayMedia, getSupportedConstraints: () => ({ restrictOwnAudio }) });
  return {
    microphone, getDisplayMedia, screens,
    /** The picture of the last screen. */
    get picture() { return screens.at(-1)!.getVideoTracks()[0]!; },
    get recorder() { return microphone.recorder; },
    /** Whether anything still sees or hears. */
    get open() { return microphone.listens || screens.some(screen => screen.getTracks().some(({ readyState }) => readyState === 'live')); },
  };
}

/** What a tab in the background says, until the end of the test. */
export function hide(hidden: boolean) {
  Object.defineProperty(document, 'hidden', { configurable: true, value: hidden });
  onTestFinished(() => { Reflect.deleteProperty(document, 'hidden'); });
  document.dispatchEvent(new Event('visibilitychange'));
}

/** Plays nothing, like a browser does it: what it does by itself comes later. */
class Sound extends EventTarget {
  static readonly all: Sound[] = [];
  paused = true;
  currentTime = 0;
  playbackRate = 1;
  sinkId = '';
  #src = '';
  constructor() {
    super();
    Sound.all.push(this);
  }

  get src() { return this.#src; }
  set src(address: string) {
    this.#src = address;
    this.load();
  }

  removeAttribute() { this.#src = ''; }
  /** Starts over with the address it has. Nobody hears of that. */
  load() {
    this.paused = true;
    this.currentTime = 0;
    this.playbackRate = 1;
  }

  play() {
    this.paused = false;
    this.#say('play');
    return Promise.resolve();
  }

  pause() {
    if (this.paused) return;
    this.paused = true;
    this.#say('pause');
  }

  setSinkId(output: string) {
    this.sinkId = output;
    return Promise.resolve();
  }

  /** It came to its end, or something is wrong with it. */
  tell(event: 'ended' | 'error') {
    this.paused = true;
    this.dispatchEvent(new Event(event));
  }

  #say(event: string) { queueMicrotask(() => this.dispatchEvent(new Event(event))); }
}

/** Speakers that make no sound, and the addresses of the files that are open. */
export function stubSpeakers() {
  Sound.all.length = 0;
  const files = new Map<string, Blob>();
  let last = 0;
  vi.stubGlobal('Audio', Sound);
  URL.createObjectURL = file => {
    files.set('blob:' + ++last, file as Blob);
    return 'blob:' + last;
  };
  URL.revokeObjectURL = address => { files.delete(address); };
  onTestFinished(() => {
    Reflect.deleteProperty(URL, 'createObjectURL');
    Reflect.deleteProperty(URL, 'revokeObjectURL');
    vi.unstubAllGlobals();
  });
  return {
    files,
    get sound() { return Sound.all.at(-1)!; },
    /** The file that is heard right now. */
    get heard() {
      const sound = Sound.all.at(-1);
      return sound && !sound.paused ? files.get(sound.src) : undefined;
    },
  };
}
