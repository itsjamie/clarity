import { hide, stubMicrophone } from '@/testing/recorder';
import { Playing } from '../../session/playing';
import { VoiceRecording } from './voice-recording';

const processing = { echoCancellation: true, noiseSuppression: false, autoGainControl: true };
const wait = (milliseconds = 0) => vi.advanceTimersByTimeAsync(milliseconds);

/** The row that shows a red dot and the time. */
const newRow = () => {
  const row = document.body.appendChild(document.createElement('div'));
  row.innerHTML = '<span role="timer"></span>';
  return row;
};

/** A recorder that is on the screen. */
function show({ input = '', most = 50 * 1024 * 1024, channels = 1, playing = new Playing() } = {}) {
  const microphone = stubMicrophone({ channels });
  const done = vi.fn();
  const recording = new VoiceRecording({ nonce: 'n', microphone: { input, processing }, playing, most, done });
  const row = newRow();
  return { microphone, done, recording, row, gone: recording.show(row) };
}

/** One that has listened for two seconds. */
async function record(options = {}) {
  const shown = show(options);
  await wait(2_000);
  expect(shown.recording.getSnapshot()).toHaveProperty('levels.length', 20);
  expect(shown.microphone.listens).toBe(true);
  return shown;
}

const kept = (note?: string) => ({
  kind: 'select', nonce: 'n', file: expect.any(File) as File,
  media: { kind: 'voice', milliseconds: expect.any(Number) as number, waveform: expect.any(Array) as number[], recorded: true, ...(note && { note }) },
});

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

it('opens the microphone and the cleanup that someone chose, in mono, and small enough to send', async () => {
  const { microphone } = await record({ input: 'desk' });
  expect(microphone.getUserMedia).toHaveBeenCalledExactlyOnceWith({ audio: { deviceId: { exact: 'desk' }, channelCount: 1, ...processing }, video: false });
  expect(microphone.recorder.options).toEqual({ mimeType: 'audio/webm;codecs=opus', audioBitsPerSecond: 32_000 });
});

it('mixes a microphone with two channels into one', async () => {
  const { microphone } = await record({ channels: 2 });
  expect(microphone.recorder.stream).toEqual({ channelCount: 1 });
});

it('hears the last words after Stop, then closes the microphone and keeps the recording', async () => {
  const { microphone, done, recording } = await record();
  recording.stop();
  await wait(150);
  expect(microphone.recorder.state).toBe('recording');
  expect(microphone.listens).toBe(true);
  await wait(50);
  expect(microphone.listens).toBe(false);
  expect(done).toHaveBeenCalledExactlyOnceWith(kept(), undefined);
  const { file, media } = done.mock.calls[0]![0] as { file: File; media: { milliseconds: number; waveform: number[] } };
  expect(file).toMatchObject({ name: 'Voice message.webm', type: 'audio/webm', size: 1_000 });
  // The time after the press counts too.
  expect(media.milliseconds).toBe(2_200);
  expect(media.waveform).toHaveLength(22);
  await wait(60_000);
  expect(vi.getTimerCount()).toBe(0);
});

it('sends it once the last words are in, with what it answers', async () => {
  const { microphone, done, recording } = await record();
  recording.send({ id: 'q', revision: 2 });
  await wait(200);
  expect(microphone.listens).toBe(false);
  expect(done).toHaveBeenCalledExactlyOnceWith(kept(), { replyTo: { id: 'q', revision: 2 } });
});

const left = 'The recording stopped when you left.';
it.each<[string, (gone: () => void) => void]>([
  ['its row is gone', gone => gone()],
  ['the page goes away', () => window.dispatchEvent(new Event('pagehide'))],
  ['someone looks at another tab', () => hide(true)],
])('closes the microphone at once when %s, and keeps what was said', async (_, leave) => {
  const { microphone, done, gone } = await record();
  leave(gone);
  await wait();
  expect(microphone.listens).toBe(false);
  expect(done).toHaveBeenCalledExactlyOnceWith(kept(left), undefined);
});

it('closes it as soon as anything else is where the red dot was', async () => {
  const { microphone, done, row } = await record();
  vi.spyOn(row.firstElementChild!, 'getBoundingClientRect').mockReturnValue(new DOMRect(60, 700, 40, 20));
  const there = vi.spyOn(document, 'elementFromPoint').mockReturnValue(row);
  await wait(500);
  // While a phone turns, there may be nothing at all for a moment.
  there.mockReturnValue(null);
  await wait(500);
  expect(microphone.listens).toBe(true);
  expect(there).toHaveBeenLastCalledWith(80, 710);
  there.mockReturnValue(document.body);
  await wait(100);
  expect(microphone.listens).toBe(false);
  expect(done).toHaveBeenCalledExactlyOnceWith(kept(left), undefined);
});

it('lets nothing play into it: it stops what plays, and ends when something else begins', async () => {
  const playing = new Playing();
  const before = vi.fn();
  playing.begin(before);
  const { microphone, done } = await record({ playing });
  expect(before).toHaveBeenCalledOnce();
  playing.begin(vi.fn());
  expect(microphone.listens).toBe(false);
  await wait();
  expect(done).toHaveBeenCalledExactlyOnceWith(kept('The recording stopped when you played something.'), undefined);
});

it('still sends what someone sent right before they left', async () => {
  const { microphone, done, recording, gone } = await record();
  recording.send();
  gone();
  await wait();
  expect(microphone.listens).toBe(false);
  expect(done).toHaveBeenCalledExactlyOnceWith(kept(), { replyTo: undefined });
});

it('goes on when React leaves and enters again at once', async () => {
  const { microphone, done, recording, row, gone } = show();
  gone();
  recording.show(row);
  await wait(500);
  expect(microphone.getUserMedia).toHaveBeenCalledOnce();
  expect(recording.getSnapshot()).toHaveProperty('levels.length', 5);
  expect(done).not.toHaveBeenCalled();
});

describe('while the browser asks for the microphone', () => {
  function asked() {
    const microphone = stubMicrophone();
    let answer!: (allowed: boolean) => void;
    microphone.getUserMedia.mockImplementation(() => new Promise((resolve, reject) => {
      answer = allowed => { if (allowed) resolve(microphone.open()); else reject(new DOMException('', 'NotAllowedError')); };
    }));
    const done = vi.fn();
    const recording = new VoiceRecording({ nonce: 'n', microphone: { input: '', processing }, playing: new Playing(), most: 1e6, done });
    return { microphone, done, recording, gone: recording.show(newRow()), answer: (allowed = true) => { answer(allowed); return wait(); } };
  }

  it('closes a microphone that comes after someone left, and keeps nothing', async () => {
    const { microphone, done, gone, answer } = asked();
    gone();
    await wait();
    expect(done).toHaveBeenCalledExactlyOnceWith({ kind: 'cancel' });
    await answer();
    expect(microphone.tracks).toHaveLength(1);
    expect(microphone.listens).toBe(false);
    expect(done).toHaveBeenCalledOnce();
  });

  it('waits, although the question of a phone hides the page, and opens nothing for a page that is still hidden', async () => {
    const { microphone, done, recording, answer } = asked();
    hide(true);
    await wait();
    expect(recording.getSnapshot()).toEqual({ kind: 'opening' });
    await answer();
    expect(microphone.listens).toBe(false);
    expect(done).toHaveBeenCalledExactlyOnceWith({ kind: 'cancel' });
  });

  it('starts when the page is back by then', async () => {
    const { microphone, recording, answer } = asked();
    hide(true);
    hide(false);
    await answer();
    expect(recording.getSnapshot()).toEqual({ kind: 'recording', levels: [] });
    expect(microphone.listens).toBe(true);
  });

  it('says what to do when the answer is no, and listens to nothing', async () => {
    const { microphone, done, answer } = asked();
    await answer(false);
    expect(done).toHaveBeenCalledExactlyOnceWith({ kind: 'refuse', nonce: 'n', error: 'Your browser blocks the microphone. Allow it for this site, then try again.' });
    expect(microphone.listens).toBe(false);
  });
});

it.each([
  ['NotFoundError', '', 'No microphone is connected. Connect one, then try again.'],
  ['OverconstrainedError', 'desk', 'The microphone you chose isn’t connected. Connect it, or choose another one in the settings.'],
  ['NotReadableError', '', 'Your microphone isn’t working. Try again, or choose another one in the settings.'],
])('says what helps against %s', async (name, input, error) => {
  const microphone = stubMicrophone();
  microphone.getUserMedia.mockRejectedValue(new DOMException('', name));
  const done = vi.fn();
  new VoiceRecording({ nonce: 'n', microphone: { input, processing }, playing: new Playing(), most: 1e6, done }).show(newRow());
  await wait();
  expect(done).toHaveBeenCalledExactlyOnceWith({ kind: 'refuse', nonce: 'n', error });
  expect(microphone.listens).toBe(false);
});

it('closes the microphone of a browser that cannot record it after all', async () => {
  const { microphone, done } = show();
  vi.stubGlobal('MediaRecorder', class { constructor() { throw new DOMException('', 'NotSupportedError'); } });
  await wait();
  expect(microphone.tracks).toHaveLength(1);
  expect(microphone.listens).toBe(false);
  expect(done).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ kind: 'refuse' }));
});

it.each<[string, (microphone: ReturnType<typeof stubMicrophone>) => void]>([
  ['says so', ({ tracks }) => tracks[0]!.dispatchEvent(new Event('ended'))],
  ['ends the recording by itself', ({ recorder }) => recorder.stop()],
])('keeps what was said when the microphone is gone and the browser %s', async (_, lose) => {
  const { microphone, done } = await record();
  lose(microphone);
  await wait();
  expect(microphone.listens).toBe(false);
  expect(done).toHaveBeenCalledExactlyOnceWith(kept('Your microphone was disconnected, so the recording stopped.'), undefined);
});

const full = 'That’s as long as a voice message can be, so the recording stopped.';
it('stops after ten minutes and waits', async () => {
  const { microphone, done, recording } = await record();
  await wait(597_900);
  expect(recording.getSnapshot().kind).toBe('recording');
  await wait(300);
  expect(microphone.listens).toBe(false);
  expect(done).toHaveBeenCalledExactlyOnceWith(kept(full), undefined);
  expect(done.mock.calls[0]![0]).toHaveProperty('media.milliseconds', 600_000);
});

it('stops before the file is larger than the server takes', async () => {
  const { microphone, done } = await record({ most: 100_000 });
  microphone.recorder.give(50_000);
  await wait(1_000);
  expect(done).not.toHaveBeenCalled();
  microphone.recorder.give(1_000);
  await wait(200);
  expect(microphone.listens).toBe(false);
  expect(done).toHaveBeenCalledExactlyOnceWith(kept(full), undefined);
});

it('says so when there is nothing in it', async () => {
  const { microphone, done, recording } = await record();
  vi.spyOn(microphone.recorder, 'give').mockImplementation(() => {});
  recording.stop();
  await wait(200);
  expect(done).toHaveBeenCalledExactlyOnceWith({ kind: 'refuse', nonce: 'n', error: 'Nothing was recorded. Try again.' });
});

it('keeps the screen of a phone on, for as long as it listens', async () => {
  const release = vi.fn(() => Promise.resolve());
  const request = vi.fn(() => Promise.resolve({ release }));
  Object.defineProperty(navigator, 'wakeLock', { configurable: true, value: { request } });
  onTestFinished(() => { Reflect.deleteProperty(navigator, 'wakeLock'); });
  const { recording } = await record();
  expect(request).toHaveBeenCalledExactlyOnceWith('screen');
  expect(release).not.toHaveBeenCalled();
  recording.stop();
  await wait(200);
  expect(release).toHaveBeenCalledOnce();
});
