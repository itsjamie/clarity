import { CaptureUnsupportedError } from '@/lib/media/capture-problem';
import { canCaptureScreen, ScreenCaptureManager } from './screen-capture-manager';

describe('ScreenCaptureManager', () => {
  const originalSecureContext = Object.getOwnPropertyDescriptor(window, 'isSecureContext');
  const originalMediaDevices = Object.getOwnPropertyDescriptor(navigator, 'mediaDevices');

  afterEach(() => {
    restoreProperty(window, 'isSecureContext', originalSecureContext);
    restoreProperty(navigator, 'mediaDevices', originalMediaDevices);
  });

  it('reports missing audio until the source changes to one with audio', async () => {
    const pick = installDisplayCapture(createCaptureStream(false));
    const manager = new ScreenCaptureManager(vi.fn(), vi.fn());
    const videoOnly = await manager.start('text', true, '1440p');
    expect(videoOnly.settings.hasAudio).toBe(false);
    pick.mockResolvedValueOnce(createCaptureStream(true));
    const replacement = await manager.changeSource('text', true, '1440p', () => Promise.resolve([]));
    expect(replacement.settings.hasAudio).toBe(true);
  });

  it('remembers what a source was asked for, so a later choice can say it has to wait', async () => {
    const pick = installDisplayCapture(createCaptureStream(false));
    const manager = new ScreenCaptureManager(vi.fn(), vi.fn());
    const first = await manager.start('text', false, '1440p');
    expect(first.settings.requested).toEqual({ mode: 'text', resolution: '1440p' });
    pick.mockResolvedValueOnce(createCaptureStream(false));
    const second = await manager.changeSource('motion', false, '4k', () => Promise.resolve([]));
    expect(second.settings.requested).toEqual({ mode: 'motion', resolution: '4k' });
  });

  it('knows a browser that shares no screens before a picker is asked for', async () => {
    installDisplayCapture(createCaptureStream(false));
    expect(canCaptureScreen()).toBe(true);
    Object.defineProperty(navigator, 'mediaDevices', { configurable: true, value: {} });
    expect(canCaptureScreen()).toBe(false);
    await expect(new ScreenCaptureManager(vi.fn(), vi.fn()).start('text', false, '1440p'))
      .rejects.toBeInstanceOf(CaptureUnsupportedError);
  });

  it('prefers window audio when shared audio is requested', async () => {
    const getDisplayMedia = installDisplayCapture(createCaptureStream(true));
    const manager = new ScreenCaptureManager(vi.fn(), vi.fn());

    await manager.start('text', true, '1440p');

    expect(getDisplayMedia).toHaveBeenCalledWith(
      expect.objectContaining({
        audio: true,
        windowAudio: 'window',
      }),
    );
    expect(getDisplayMedia.mock.calls[0]?.[0]).not.toHaveProperty('systemAudio');
  });

  it('holds the sound back and lets it out again without a new question', async () => {
    const source = createCaptureStream(true);
    const pick = installDisplayCapture(source);
    const manager = new ScreenCaptureManager(vi.fn(), vi.fn());
    await manager.start('text', true, '1440p');
    expect(sound(source).enabled).toBe(true);
    manager.shareSound(false);
    expect(sound(source).enabled).toBe(false);
    manager.shareSound(true);
    expect(sound(source).enabled).toBe(true);
    expect(pick).toHaveBeenCalledOnce();
  });

  it('follows the switch while the next source is picked and put in place', async () => {
    const [first, next] = [createCaptureStream(true), createCaptureStream(true)];
    const pick = installDisplayCapture(first);
    const manager = new ScreenCaptureManager(vi.fn(), vi.fn());
    await manager.start('text', true, '1440p');
    let picked!: (stream: MediaStream) => void;
    pick.mockReturnValueOnce(new Promise((resolve) => { picked = resolve; }));
    const heard: boolean[][] = [];
    const change = manager.changeSource('text', true, '1440p', async (stream) => {
      // From here on some of the others hear the next source, and some still the first one.
      const both = () => heard.push([sound(first).enabled, sound(stream).enabled]);
      both();
      manager.shareSound(true);
      both();
      manager.shareSound(false);
      both();
      return Promise.resolve([]);
    });
    manager.shareSound(false);
    expect(sound(first).enabled).toBe(false);
    picked(next);
    await change;
    expect(heard).toEqual([[false, false], [true, true], [false, false]]);
    expect(sound(next).enabled).toBe(false);
  });

  it('tells when the sound of a source ends while its picture goes on', async () => {
    vi.useFakeTimers();
    onTestFinished(() => { vi.useRealTimers(); });
    const [alone, together] = [createCaptureStream(true), createCaptureStream(true)];
    const pick = installDisplayCapture(alone);
    const ended = vi.fn();
    const manager = new ScreenCaptureManager(vi.fn(), ended);
    await manager.start('text', true, '1440p');
    end(sound(alone));
    await vi.advanceTimersByTimeAsync(1_000);
    expect(ended).toHaveBeenCalledExactlyOnceWith(alone);
    // The browser ends the picture right after the sound: that is the end of the source.
    manager.stop();
    pick.mockResolvedValueOnce(together);
    await manager.start('text', true, '1440p');
    end(sound(together));
    end(together.getVideoTracks()[0]!);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(ended).toHaveBeenCalledOnce();
  });

  it('releases replacement audio and video if the swap throws while preserving the original source', async () => {
    const current = createCaptureStream(true);
    const replacement = createCaptureStream(true);
    const pick = installDisplayCapture(current);
    const manager = new ScreenCaptureManager(vi.fn(), vi.fn());
    await manager.start('text', true, '1440p');
    pick.mockResolvedValueOnce(replacement);
    const stop = replacement.getTracks().map((track) => vi.spyOn(track, 'stop'));
    await expect(manager.changeSource('text', true, '1440p', () =>
      Promise.reject(new Error('Sender failed')))).rejects.toThrow('Sender failed');
    for (const spy of stop) expect(spy).toHaveBeenCalledOnce();
    expect(manager.stream).toBe(current);
  });

  it('discards a late source picker result without touching the resumed capture', async () => {
    const previous = createCaptureStream(false);
    const late = createCaptureStream(true);
    const resumed = createCaptureStream(false);
    const pick = installDisplayCapture(previous);
    const manager = new ScreenCaptureManager(vi.fn(), vi.fn());
    await manager.start('text', false, '1440p');
    const stop = late.getTracks().map((track) => vi.spyOn(track, 'stop'));
    let finish!: (stream: MediaStream) => void;
    pick.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    const replace = vi.fn<() => Promise<string[]>>();
    const swap = manager.changeSource('text', true, '1440p', replace);
    manager.stop();
    pick.mockResolvedValueOnce(resumed);
    await manager.start('text', false, '1440p');
    finish(late);
    await expect(swap).rejects.toMatchObject({ name: 'AbortError' });
    expect(replace).not.toHaveBeenCalled();
    for (const spy of stop) expect(spy).toHaveBeenCalledOnce();
    expect(manager.stream).toBe(resumed);
  });

  it('excludes window audio when shared audio is disabled', async () => {
    const getDisplayMedia = installDisplayCapture(createCaptureStream(false));
    const manager = new ScreenCaptureManager(vi.fn(), vi.fn());

    await manager.start('text', false, '1440p');

    expect(getDisplayMedia).toHaveBeenCalledWith(
      expect.objectContaining({
        audio: false,
        windowAudio: 'exclude',
      }),
    );
    expect(getDisplayMedia.mock.calls[0]?.[0]).not.toHaveProperty('systemAudio');
  });

  it.each([
    ['1440p', 2560, 1440],
    ['4k', 3840, 2160],
  ] as const)('requests the %s capture target on the native track', async (resolution, width, height) => {
    const getDisplayMedia = installDisplayCapture(createCaptureStream(false));
    const manager = new ScreenCaptureManager(vi.fn(), vi.fn());

    await manager.start('text', false, resolution);

    const options = getDisplayMedia.mock.calls[0]?.[0];
    expect(options?.video).toEqual(expect.objectContaining({
      width: { ideal: width },
      height: { ideal: height },
    }));
  });

  it.each([
    ['text', 30],
    ['motion', 60],
  ] as const)('targets %s capture at %i FPS on the native track', async (mode, frameRate) => {
    const getDisplayMedia = installDisplayCapture(createCaptureStream(false));
    const manager = new ScreenCaptureManager(vi.fn(), vi.fn());

    await manager.start(mode, false, '1440p');

    const options = getDisplayMedia.mock.calls[0]?.[0];
    expect(options?.video).toEqual(expect.objectContaining({
      frameRate: { ideal: frameRate },
    }));
  });
});

function installDisplayCapture(stream: MediaStream) {
  const getDisplayMedia = vi
    .fn<(options: DisplayMediaStreamOptions) => Promise<MediaStream>>()
    .mockResolvedValue(stream);
  Object.defineProperty(window, 'isSecureContext', {
    configurable: true,
    value: true,
  });
  Object.defineProperty(navigator, 'mediaDevices', {
    configurable: true,
    value: { getDisplayMedia },
  });
  return getDisplayMedia;
}

const sound = (stream: MediaStream) => stream.getAudioTracks()[0]!;

/** What the browser does when a source goes away by itself. */
function end(track: MediaStreamTrack) {
  Object.assign(track, { readyState: 'ended' });
  track.dispatchEvent(new Event('ended'));
}

function createTrack(more: object = {}): MediaStreamTrack {
  return Object.assign(new EventTarget(), {
    enabled: true, readyState: 'live', contentHint: '', stop: vi.fn(), ...more,
  }) as unknown as MediaStreamTrack;
}

function createCaptureStream(withAudio: boolean): MediaStream {
  const videoTrack = createTrack({
    getSettings: () => ({
      width: 1920,
      height: 1080,
      frameRate: 30,
      displaySurface: 'window',
    }),
  });
  const audioTrack = createTrack();
  const audioTracks = withAudio ? [audioTrack] : [];

  return {
    getVideoTracks: () => [videoTrack],
    getAudioTracks: () => audioTracks,
    getTracks: () => [videoTrack, ...audioTracks],
  } as unknown as MediaStream;
}

function restoreProperty(
  target: Window | Navigator,
  property: 'isSecureContext' | 'mediaDevices',
  descriptor: PropertyDescriptor | undefined,
): void {
  if (descriptor) {
    Object.defineProperty(target, property, descriptor);
  } else {
    Reflect.deleteProperty(target, property);
  }
}
