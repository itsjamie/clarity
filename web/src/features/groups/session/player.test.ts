import { stubSpeakers } from '@/testing/recorder';
import type { MediaInfo } from './file-machine';
import { TransferError } from './file-transfer';
import type { Clip } from './player-machine';
import { VoicePlayer } from './player';
import { Playing } from './playing';

const at = { groupId: 'g', channelId: 't' };
const media: MediaInfo = { type: 'available', kind: 'voice', name: 'Voice message.webm', size: 9, milliseconds: 8_000, poster: false, expiresAt: 1 };
const clip = (id: string): Clip => ({ id, milliseconds: 8_000, from: { at, media } });
const wait = (milliseconds = 0) => vi.advanceTimersByTimeAsync(milliseconds);

/** A player whose files come when the test says so. */
function open() {
  const speakers = stubSpeakers();
  const transfers: { id: string; signal: AbortSignal; come: (file?: Blob) => Promise<unknown>; fail: (error: Error) => Promise<unknown> }[] = [];
  const playing = new Playing();
  const options = {
    playing, output: () => '',
    fetch: vi.fn((id: string, _: unknown, signal: AbortSignal) => new Promise<Blob>((resolve, reject) => transfers.push({
      id, signal,
      come: (file = new Blob([id])) => { resolve(file); return wait(); },
      fail: error => { reject(error); return wait(); },
    }))),
  };
  const player = new VoicePlayer(options);
  const kind = () => player.getSnapshot().kind;
  return { player, playing, options, transfers, speakers, kind };
}

/** One that plays the message a. */
async function play() {
  const opened = open();
  opened.player.press(clip('a'));
  await opened.transfers[0]!.come();
  expect(opened.kind()).toBe('playing');
  expect(await opened.speakers.heard?.text()).toBe('a');
  return opened;
}

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

it('fetches a message at the first press, and only then', async () => {
  const { player, options, transfers, speakers, kind } = open();
  player.press(clip('a'));
  expect(options.fetch).toHaveBeenCalledExactlyOnceWith('a', { at, media }, expect.any(AbortSignal));
  expect(kind()).toBe('loading');
  expect(speakers.heard).toBeUndefined();
  await transfers[0]!.come();
  expect(await speakers.heard?.text()).toBe('a');
  speakers.sound.currentTime = 3.2;
  await wait(50);
  expect(player.getSnapshot()).toMatchObject({ kind: 'playing', at: 3_200 });
  player.press(clip('a'));
  expect(speakers.heard).toBeUndefined();
  await wait(1_000);
  player.press(clip('a'));
  await wait();
  // It goes on where it was, with the file it has.
  expect(speakers.sound.currentTime).toBe(3.2);
  expect(speakers.heard).toBeDefined();
  expect(options.fetch).toHaveBeenCalledOnce();
});

it('gives up loading with a second press, and plays nothing that comes late', async () => {
  const { player, transfers, speakers, kind } = open();
  player.press(clip('a'));
  player.press(clip('a'));
  expect(transfers[0]!.signal.aborted).toBe(true);
  await transfers[0]!.come();
  expect(kind()).toBe('idle');
  expect(speakers.files.size).toBe(0);
});

it('plays one at a time, and lets go of the file of the one before', async () => {
  const { player, transfers, speakers } = await play();
  player.press(clip('b'));
  expect(speakers.heard).toBeUndefined();
  expect(speakers.files.size).toBe(0);
  await transfers[1]!.come();
  expect(await speakers.heard?.text()).toBe('b');
  expect(speakers.files.size).toBe(1);
  // One that someone just recorded is here already.
  player.press({ id: 'n', milliseconds: 1_000, from: new Blob(['mine']) });
  expect(await speakers.heard?.text()).toBe('mine');
  await wait(1_000);
  expect(player.getSnapshot()).toMatchObject({ kind: 'playing', clip: { id: 'n' } });
  player.drop('b');
  expect(speakers.heard).toBeDefined();
  player.drop('n');
  expect(speakers.heard).toBeUndefined();
  expect(speakers.files.size).toBe(0);
  expect(vi.getTimerCount()).toBe(0);
});

it('plays on after two quick presses, though the browser tells of the pause late', async () => {
  const { player, speakers, kind } = await play();
  player.press(clip('a'));
  player.press(clip('a'));
  await wait();
  expect(kind()).toBe('playing');
  expect(speakers.heard).toBeDefined();
});

it('makes room for a video, and a video for it', async () => {
  const { player, playing, speakers, kind } = await play();
  const video = vi.fn();
  playing.begin(video);
  expect(kind()).toBe('paused');
  expect(speakers.heard).toBeUndefined();
  player.press(clip('a'));
  expect(video).toHaveBeenCalledOnce();
  await wait();
  expect(speakers.heard).toBeDefined();
});

it('does not play over a video that someone started while it loaded', async () => {
  const { player, playing, transfers, speakers, kind } = open();
  player.press(clip('a'));
  playing.begin(vi.fn());
  await transfers[0]!.come();
  expect(kind()).toBe('idle');
  expect(speakers.heard).toBeUndefined();
});

it('begins where someone seeks, before it plays and while it does', async () => {
  const { player, transfers, speakers } = open();
  player.seek(clip('a'), 5_000);
  await transfers[0]!.come();
  expect(speakers.sound.currentTime).toBe(5);
  expect(speakers.heard).toBeDefined();
  player.seek(clip('a'), 1_000);
  expect(speakers.sound.currentTime).toBe(1);
  expect(speakers.heard).toBeDefined();
  // At its end it waits at the start.
  speakers.sound.tell('ended');
  expect(player.getSnapshot()).toMatchObject({ kind: 'paused', at: 0 });
  expect(speakers.sound.currentTime).toBe(0);
  player.press(clip('a'));
  await wait();
  expect(speakers.heard).toBeDefined();
});

it('plays all of them as fast as the last choice', async () => {
  const { player, transfers, speakers } = await play();
  player.faster();
  expect(speakers.sound.playbackRate).toBe(1.5);
  player.press(clip('b'));
  await transfers[1]!.come();
  expect(speakers.sound.playbackRate).toBe(1.5);
  player.faster();
  expect(player.speed).toBe(2);
  player.faster();
  expect(speakers.sound.playbackRate).toBe(1);
});

it('follows the buttons of a headset', async () => {
  const { speakers, kind } = await play();
  speakers.sound.pause();
  await wait();
  expect(kind()).toBe('paused');
  void speakers.sound.play();
  await wait();
  expect(kind()).toBe('playing');
});

it('plays through the speakers that someone chose, and aloud nowhere else', async () => {
  const { player, options, transfers, speakers } = open();
  options.output = () => 'headset';
  player.press(clip('a'));
  await transfers[0]!.come();
  expect(speakers.sound.sinkId).toBe('headset');
  expect(speakers.heard).toBeDefined();
  options.output = () => 'gone';
  vi.spyOn(speakers.sound, 'setSinkId').mockRejectedValue(new DOMException('', 'NotFoundError'));
  player.press(clip('b'));
  await transfers[1]!.come();
  expect(speakers.heard).toBeUndefined();
  expect(player.getSnapshot()).toMatchObject({ kind: 'failed', clip: { id: 'b' }, error: 'The speakers you chose aren’t connected. Connect them, or choose others in the settings.' });
  expect(speakers.files.size).toBe(0);
});

it('says why a file did not come, and tries again with the next press', async () => {
  const { player, transfers, speakers } = open();
  player.press(clip('a'));
  await transfers[0]!.fail(new TransferError('notFound'));
  expect(player.getSnapshot()).toMatchObject({ kind: 'failed', error: 'This file is no longer available.' });
  player.press(clip('a'));
  await transfers[1]!.come();
  expect(speakers.heard).toBeDefined();
});

it('keeps a file that this browser cannot play, for someone who wants to save it', async () => {
  const { player, transfers, speakers } = open();
  player.press(clip('a'));
  const file = new Blob(['a']);
  vi.spyOn(speakers.sound, 'play').mockRejectedValue(new DOMException('', 'NotSupportedError'));
  await transfers[0]!.come(file);
  expect(player.getSnapshot()).toMatchObject({ kind: 'foreign', file });
  // Another browser notices it in the middle.
  player.press(clip('b'));
  vi.mocked(speakers.sound.play).mockResolvedValue();
  await transfers[1]!.come();
  speakers.sound.tell('error');
  expect(player.getSnapshot()).toMatchObject({ kind: 'foreign', clip: { id: 'b' } });
});

it('waits with the file when the browser wants another press', async () => {
  const { player, transfers, speakers, kind } = open();
  player.press(clip('a'));
  vi.spyOn(speakers.sound, 'play').mockRejectedValueOnce(new DOMException('', 'NotAllowedError'));
  await transfers[0]!.come();
  expect(kind()).toBe('paused');
  player.press(clip('a'));
  await wait();
  expect(speakers.heard).toBeDefined();
  expect(transfers).toHaveLength(1);
});

it('tells when it is heard without its card, and never for a recording that nobody sent', async () => {
  const { player } = await play();
  expect(player.elsewhere).toMatchObject({ clip: { id: 'a' } });
  const heard = vi.fn();
  player.subscribe(heard);
  const gone = player.show('a');
  expect(heard).toHaveBeenCalledOnce();
  expect(player.elsewhere).toBeUndefined();
  gone();
  expect(heard).toHaveBeenCalledTimes(2);
  expect(player.elsewhere).toBeDefined();
  player.press({ id: 'n', milliseconds: 1_000, from: new Blob(['mine']) });
  expect(player.elsewhere).toBeUndefined();
});
