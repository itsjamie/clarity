import { stubScreen } from '@/testing/recorder';
import { readVideo } from './read-video';
import { ScreenRecorder } from './screen-recorder';

vi.mock('./read-video');

const at = { groupId: 'crew', channelId: 'general' };
const MB = 1024 * 1024;
const processing = { echoCancellation: true, noiseSuppression: false, autoGainControl: true };
const file = new File(['film'], 'Screen recording.webm');
const media = { kind: 'video', milliseconds: 5_000, width: 1920, height: 1080 } as const;
const wait = (milliseconds = 0) => vi.advanceTimersByTimeAsync(milliseconds);

beforeEach(() => {
  vi.useFakeTimers();
  vi.mocked(readVideo).mockReset().mockResolvedValue({ file, media });
});
afterEach(() => { vi.useRealTimers(); });

/** A recorder with the question open. */
function ask({ calling = false, input = '', most = 50 * MB, ...options }: { calling?: boolean; input?: string; most?: number } & Parameters<typeof stubScreen>[0] = {}) {
  const screen = stubScreen(options);
  const mute = vi.fn();
  const tell = vi.fn();
  const recorder = new ScreenRecorder({
    media: { preferences: { input, processing }, getSnapshot: () => calling ? { engine: { mute } } : null } as unknown as ConstructorParameters<typeof ScreenRecorder>[0]['media'],
    most: () => most, tell,
  });
  onTestFinished(() => { recorder.forget(); });
  recorder.ask(at);
  return { screen, mute, tell, recorder, now: () => recorder.getSnapshot() };
}

/** One that records. */
async function record({ microphone = false, ...options }: { microphone?: boolean } & Parameters<typeof ask>[0] = {}) {
  const asked = ask(options);
  if (microphone) await asked.recorder.include(true);
  await asked.recorder.choose();
  expect(asked.now()).toMatchObject({ kind: 'recording', at, microphone });
  return asked;
}

describe('the screen', () => {
  it('comes with its sound, at a size and a rate that fit two minutes into 50 MB', async () => {
    const { screen } = await record();
    expect(screen.getDisplayMedia).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
      video: { width: { max: 1920 }, height: { max: 1080 }, frameRate: { max: 30 } },
      audio: { suppressLocalAudioPlayback: false, restrictOwnAudio: true }, systemAudio: 'include',
    }));
    const { stream, options } = screen.recorder;
    expect(options).toEqual({ mimeType: 'video/webm;codecs=vp8,opus', videoBitsPerSecond: 3_000_000, audioBitsPerSecond: 128_000 });
    expect(stream.getTracks()).toEqual([screen.picture, ...screen.screens[0]!.getAudioTracks()]);
    // Nothing but the screen is open.
    expect(screen.microphone.getUserMedia).not.toHaveBeenCalled();
    expect(screen.microphone.contexts.open).toBe(0);
  });

  it('is a VP9 film where the browser can make one', async () => {
    const { screen, recorder } = ask();
    const known = vi.spyOn(MediaRecorder, 'isTypeSupported').mockImplementation(type => type.startsWith('video/webm'));
    onTestFinished(() => { known.mockRestore(); });
    await recorder.choose();
    expect(screen.recorder.options.mimeType).toBe('video/webm;codecs=vp9,opus');
  });

  it('is a film without sound when it has none, because Firefox would wait for one', async () => {
    const { screen } = await record({ silent: true });
    expect(screen.recorder.options.mimeType).toBe('video/webm;codecs=vp8');
  });

  it('leaves the sound of the computer out where the browser would record a call that begins later', async () => {
    const { screen } = await record({ restrictOwnAudio: false });
    expect(screen.getDisplayMedia).toHaveBeenCalledWith(expect.objectContaining({ systemAudio: 'exclude' }));
  });

  it('is not recorded when someone closes the picker', async () => {
    const { screen, recorder, tell, now } = ask();
    screen.getDisplayMedia.mockRejectedValue(new DOMException('Permission denied by user', 'NotAllowedError'));
    await recorder.choose();
    expect(now()).toEqual({ kind: 'none' });
    expect(tell).not.toHaveBeenCalled();
  });

  it.each([
    [new DOMException('Permission denied by system', 'NotAllowedError'), 'Your computer blocks screen recording for this browser. Allow it in the system settings, then try again.'],
    [new DOMException('Could not start video source', 'NotReadableError'), 'Your screen couldn’t be recorded. Try again, or choose another window or screen.'],
  ])('is asked for again after %s', async (error, problem) => {
    const { screen, recorder, now } = ask();
    screen.getDisplayMedia.mockRejectedValueOnce(error);
    await recorder.choose();
    expect(now()).toEqual({ kind: 'asking', at, microphone: { kind: 'off' }, problem });
    await recorder.choose();
    expect(now().kind).toBe('recording');
  });

  it('is let go when the browser gives it but cannot record it', async () => {
    const { screen, recorder, now } = ask();
    vi.stubGlobal('MediaRecorder', class { static isTypeSupported = () => true; constructor() { throw new DOMException('No', 'NotSupportedError'); } });
    await recorder.choose();
    expect(now()).toMatchObject({ kind: 'asking', problem: expect.any(String) as string });
    expect(screen.open).toBe(false);
  });
});

describe('a recording', () => {
  it.each<[string, (screen: ReturnType<typeof stubScreen>, recorder: ScreenRecorder) => void | Promise<unknown>, string?]>([
    ['Stop', (_, recorder) => recorder.stop()],
    ['the browser stops the screen', screen => screen.picture.end()],
    ['two minutes are over', () => wait(115_000), 'That’s as long as a recording can be, so it stopped.'],
    ['there is no room for more', screen => screen.recorder.give(49 * MB), 'That’s as large as a recording can be, so it stopped.'],
    ['the microphone is gone', screen => screen.microphone.tracks[0]!.end(), 'Your microphone was disconnected, so the recording stopped.'],
  ])('is there to look at when %s, and nothing is open then', async (_, end, note) => {
    const { screen, recorder, tell, now } = await record({ microphone: true });
    await wait(5_000);
    expect(screen.open).toBe(true);
    await end(screen, recorder);
    await wait();
    const { nonce } = (now() as { film: { nonce: string } }).film;
    expect(now()).toEqual({ kind: 'look', at, film: { nonce, file, media: { ...media, recorded: true, microphone: true, ...(note && { note }) } } });
    expect(screen.open).toBe(false);
    expect(vi.getTimerCount()).toBe(0);
    // It has its place in the draft, but is not in it.
    expect(tell).toHaveBeenCalledExactlyOnceWith(at, { kind: 'record', of: 'video', nonce });
  });

  it('lets go of the screen with Stop, also when the recorder never says that it is done', async () => {
    const { screen, recorder, now } = await record();
    screen.recorder.stop = () => {};
    screen.recorder.give(1_000);
    recorder.stop();
    expect(now().kind).toBe('finishing');
    expect(screen.open).toBe(false);
    await wait(10_000);
    expect(now()).toMatchObject({ kind: 'look', film: { file } });
    expect(vi.getTimerCount()).toBe(0);
  });

  it('fits into what the server takes, however busy the screen is', async () => {
    const { screen: { recorder } } = await record();
    const part = 5 * MB * recorder.part / 1_000;
    let size = 0;
    for (; recorder.state === 'recording'; size += part) recorder.give(part);
    expect(size).toBeLessThan(49 * MB);
  });

  it('is as long as it took, also when nothing moved', async () => {
    const { recorder } = await record();
    await wait(7_300);
    recorder.stop();
    await wait();
    expect(readVideo).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ size: 1_000, type: 'video/webm' }), 'Screen recording.webm', 7_300);
  });

  it('asks again when nothing came of it', async () => {
    const { screen, recorder, tell, now } = await record();
    screen.recorder.give = () => {};
    recorder.stop();
    await wait();
    expect(now()).toEqual({ kind: 'asking', at, microphone: { kind: 'off' }, problem: 'Nothing was recorded. Try again.' });
    expect(tell).toHaveBeenLastCalledWith(at, { kind: 'release', nonce: expect.any(String) as string });
  });

  it('goes into the message box, or leaves it as it was', async () => {
    const { recorder, tell, now } = await record();
    const look = async () => {
      recorder.stop();
      await wait();
      return (now() as { film: { nonce: string } }).film.nonce;
    };
    const nonce = await look();
    const before = now();
    recorder.keep();
    const kept = { nonce, file, media: { ...media, recorded: true, microphone: false } };
    expect(tell).toHaveBeenNthCalledWith(2, at, { kind: 'select', ...kept });
    expect(now()).toEqual({ kind: 'none' });
    // It comes out again as it was.
    recorder.show(at, kept);
    expect(tell).toHaveBeenLastCalledWith(at, { kind: 'record', of: 'video', nonce });
    expect(now()).toEqual(before);
    recorder.keep();
    recorder.ask(at);
    await recorder.choose();
    const next = await look();
    recorder.forget();
    expect(tell).toHaveBeenLastCalledWith(at, { kind: 'release', nonce: next });
    expect(now()).toEqual({ kind: 'none' });
  });

  it('waits until the next one has begun', async () => {
    const { screen, recorder, tell, now } = await record({ microphone: true });
    recorder.stop();
    await wait();
    const look = now();
    recorder.again();
    await wait();
    // With the microphone as it was.
    expect(now()).toMatchObject({ kind: 'asking', microphone: { kind: 'on' }, last: (look as { film: object }).film });
    recorder.leave();
    expect(now()).toEqual(look);
    expect(screen.open).toBe(false);
    recorder.again();
    await wait();
    tell.mockClear();
    await recorder.choose();
    const { film } = look as { film: { nonce: string } };
    expect(tell.mock.calls).toEqual([[at, { kind: 'release', nonce: film.nonce }], [at, { kind: 'record', of: 'video', nonce: expect.any(String) as string }]]);
  });
});

describe('the microphone', () => {
  it('is the one that someone chose, and mixed into the sound of the screen', async () => {
    const { screen } = await record({ microphone: true, input: 'desk' });
    expect(screen.microphone.getUserMedia).toHaveBeenCalledExactlyOnceWith({ audio: { deviceId: { exact: 'desk' }, channelCount: 1, ...processing }, video: false });
    expect(screen.microphone.contexts.open).toBe(1);
    const [picture, ...sounds] = screen.recorder.stream.getTracks();
    expect(picture).toBe(screen.picture);
    expect(sounds).toHaveLength(1);
    expect([screen.microphone.tracks[0], ...screen.screens[0]!.getAudioTracks()]).not.toContain(sounds[0]);
  });

  it('opens when someone turns it on, and closes when they turn it off or leave', async () => {
    const { screen, recorder, now } = ask();
    await recorder.include(true);
    expect(now()).toMatchObject({ microphone: { kind: 'on' } });
    expect(screen.open).toBe(true);
    await recorder.include(false);
    expect(now()).toMatchObject({ microphone: { kind: 'off' } });
    expect(screen.open).toBe(false);
    await recorder.include(true);
    recorder.leave();
    expect(screen.open).toBe(false);
  });

  it('says in the question why it is not there, and what helps', async () => {
    const { screen, recorder, now } = ask();
    screen.microphone.getUserMedia.mockRejectedValueOnce(new DOMException('No', 'NotAllowedError'));
    await recorder.include(true);
    expect(now()).toEqual({ kind: 'asking', at, microphone: { kind: 'off' }, problem: 'Your browser blocks the microphone. Allow it for this site, then try again.' });
    await recorder.include(true);
    screen.microphone.tracks[0]!.end();
    expect(now()).toEqual({ kind: 'asking', at, microphone: { kind: 'off' }, problem: 'Your microphone isn’t working. Try again, or choose another one in the settings.' });
  });

  it('is muted in the call, and only when it is part of the recording', async () => {
    const silent = await record({ calling: true });
    expect(silent.mute).not.toHaveBeenCalled();
    const heard = await record({ calling: true, microphone: true });
    expect(heard.mute).toHaveBeenCalledExactlyOnceWith(true);
    // The voices of the others stay out.
    expect(heard.screen.getDisplayMedia).toHaveBeenCalledWith(expect.objectContaining({ systemAudio: 'exclude' }));
  });
});

describe('what comes too late', () => {
  it('is closed at once', async () => {
    const { screen, recorder, tell, now } = ask();
    const opening = recorder.include(true);
    recorder.leave();
    await opening;
    expect(screen.microphone.tracks).toHaveLength(1);
    expect(screen.open).toBe(false);
    recorder.ask(at);
    const choosing = recorder.choose();
    recorder.leave();
    await choosing;
    expect(screen.screens).toHaveLength(1);
    expect(screen.open).toBe(false);
    expect(now()).toEqual({ kind: 'none' });
    expect(tell).not.toHaveBeenCalled();
  });

  it('stays away when the page or the account goes', async () => {
    const { screen, tell, now } = await record({ microphone: true });
    window.dispatchEvent(new Event('pagehide'));
    expect(screen.microphone.tracks[0]!.readyState).toBe('ended');
    expect(screen.recorder.state).toBe('inactive');
    await wait();
    expect(screen.open).toBe(false);
    expect(vi.getTimerCount()).toBe(0);
    expect(now()).toEqual({ kind: 'none' });
    expect(readVideo).not.toHaveBeenCalled();
    expect(tell).toHaveBeenLastCalledWith(at, { kind: 'release', nonce: expect.any(String) as string });
  });
});
