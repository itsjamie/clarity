import type { VoiceSnapshot } from '@/features/voice/voice-engine';

/** Stands in for the voice engine. Use it with
 * `vi.mock('@/features/voice/voice-engine', () => import('@/testing/voice'))`. */
export const audio = {
  start: vi.fn(), stop: vi.fn(), refreshIce: vi.fn<() => boolean>(() => true),
  mute: vi.fn(), deafen: vi.fn(), test: vi.fn(), keyDown: vi.fn(), keyUp: vi.fn(), setProcessing: vi.fn(), selectInput: vi.fn(), selectOutput: vi.fn(),
  resumeAudio: vi.fn(), volume: vi.fn(), localMute: vi.fn(),
  share: vi.fn(), stopShare: vi.fn(), pauseShare: vi.fn(), shareSound: vi.fn(), dismissShare: vi.fn(), watch: vi.fn(), screenVolume: vi.fn(), screenQuality: vi.fn(),
  /** What the last engine tells the app. */
  change: vi.fn<(change: Partial<VoiceSnapshot>) => void>(),
};

const resting: VoiceSnapshot = {
  kind: 'connected', muted: true, deafened: false, pushToTalk: false, requesting: false, playbackBlocked: false,
  path: 'direct', sharing: { kind: 'idle' }, screens: [], participants: [], input: '', output: '', inputs: [], outputs: [], supportsOutput: false,
  processing: { echoCancellation: true, autoGainControl: true, noiseSuppression: true },
};

export class VoiceEngine {
  snapshot = resting;
  constructor(tell: (snapshot: VoiceSnapshot) => void) {
    audio.change = vi.fn(change => tell(this.snapshot = { ...this.snapshot, ...change }));
  }
  join(url: string, token: string) {
    audio.start(url, token);
    audio.change({});
    return Promise.resolve();
  }
  leave() {
    audio.stop();
    return Promise.resolve();
  }
  pushToTalk(on: boolean) { audio.change({ pushToTalk: on }); }
  refreshIce = audio.refreshIce;
  mute = audio.mute;
  deafen = audio.deafen;
  test = audio.test;
  keyDown = audio.keyDown;
  keyUp = audio.keyUp;
  setProcessing = audio.setProcessing;
  selectInput = audio.selectInput;
  selectOutput = audio.selectOutput;
  resumeAudio = audio.resumeAudio;
  volume = audio.volume;
  localMute = audio.localMute;
  share = audio.share;
  stopShare = audio.stopShare;
  pauseShare = audio.pauseShare;
  shareSound = audio.shareSound;
  dismissShare = audio.dismissShare;
  watch = audio.watch;
  screenVolume = audio.screenVolume;
  screenQuality = audio.screenQuality;
}
