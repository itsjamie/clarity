import { allowPlaying } from '@/testing/playback';
import { hide } from '@/testing/recorder';
import { readVideo, videoName } from './read-video';

const number = (value: number) => [value >>> 24, (value >>> 16) & 255, (value >>> 8) & 255, value & 255];
const box = (name: string, content: number[]) => [...number(8 + content.length), ...[...name].map(letter => letter.charCodeAt(0)), ...content];
/** An MP4 that says it lasts 65 seconds, with a picture of this size. */
const mp4 = (width: number, height: number) => new File([Uint8Array.from(box('moov', [
  ...box('mvhd', [0, 0, 0, 1000, 65_000].flatMap(number)),
  ...box('trak', box('tkhd', [7, 0, 0, 1, 0, 65_000, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, width * 65536, height * 65536].flatMap(number))),
]))], 'IMG_0042.MOV');

/** What a browser finds out about a video. Without a length it gives up on it. */
function browser(seen: { duration?: number; width?: number; height?: number }, stills = [40_000]) {
  const open = allowPlaying();
  const { duration, width = 0, height = 0 } = seen;
  const tell = (video: HTMLMediaElement, type: string) => queueMicrotask(() => video.dispatchEvent(new Event(type)));
  vi.spyOn(HTMLMediaElement.prototype, 'src', 'set').mockImplementation(function (this: HTMLMediaElement) { tell(this, duration ? 'loadedmetadata' : 'error'); });
  vi.spyOn(HTMLMediaElement.prototype, 'duration', 'get').mockReturnValue(duration ?? NaN);
  vi.spyOn(HTMLVideoElement.prototype, 'videoWidth', 'get').mockReturnValue(width);
  vi.spyOn(HTMLVideoElement.prototype, 'videoHeight', 'get').mockReturnValue(height);
  const sought = vi.spyOn(HTMLMediaElement.prototype, 'currentTime', 'set').mockImplementation(function (this: HTMLMediaElement) { tell(this, 'seeked'); });
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ drawImage: () => {} } as unknown as null);
  const drawn: number[][] = [];
  vi.spyOn(HTMLCanvasElement.prototype, 'toBlob').mockImplementation(function (this: HTMLCanvasElement, done, type) {
    drawn.push([this.width, this.height]);
    done(new Blob([new Uint8Array(stills[drawn.length - 1]!)], { type }));
  });
  return { open, sought, drawn };
}

it('gives a video its length, its size and a still from close to the start', async () => {
  const { open, sought, drawn } = browser({ duration: 64.96, width: 1920, height: 1080 });
  const read = await readVideo(mp4(1, 1), 'Ferry.mp4');
  expect(read?.media).toEqual({ kind: 'video', milliseconds: 64_960, width: 1920, height: 1080, still: expect.any(Blob) as Blob });
  expect(read?.media.still?.type).toBe('image/jpeg');
  expect(sought).toHaveBeenCalledExactlyOnceWith(1);
  expect(drawn).toEqual([[640, 360]]);
  expect(open.size).toBe(0);
});

it('takes a coarser still where the first one is too large, and none before one that the server refuses', async () => {
  const seen = { duration: 1, width: 300, height: 200 };
  const { sought } = browser(seen, [300_000, 200_000]);
  expect((await readVideo(mp4(1, 1), 'a.mp4'))?.media.still?.size).toBe(200_000);
  expect(sought).toHaveBeenCalledExactlyOnceWith(0.5);
  browser(seen, [300_000, 300_000]);
  expect((await readVideo(mp4(1, 1), 'a.mp4'))?.media).toEqual({ kind: 'video', milliseconds: 1000, width: 300, height: 200 });
});

it.each([
  ['the browser cannot play it', {}],
  ['only its sound would play', { duration: 65 }],
])('reads the file itself when %s', async (_, seen) => {
  browser(seen);
  const read = await readVideo(mp4(1080, 1920), 'IMG_0042.MOV');
  expect(read?.media).toEqual({ kind: 'video', milliseconds: 65_000, width: 1080, height: 1920 });
  expect(read?.file.name).toBe('IMG_0042.mov');
});

it('waits for someone to come back to the tab, because Chrome opens no video before', async () => {
  vi.useFakeTimers();
  onTestFinished(() => { vi.useRealTimers(); });
  const { open } = browser({ duration: 5, width: 1280, height: 720 });
  const src = vi.spyOn(HTMLMediaElement.prototype, 'src', 'set').mockImplementation(() => {});
  hide(true);
  const reading = readVideo(mp4(1, 1), 'Ferry.mp4');
  await vi.waitFor(() => expect(src).toHaveBeenCalled());
  await vi.advanceTimersByTimeAsync(600_000);
  expect(open.size).toBe(1);
  hide(false);
  await vi.advanceTimersByTimeAsync(4_000);
  (src.mock.contexts[0] as HTMLMediaElement).dispatchEvent(new Event('loadedmetadata'));
  expect((await reading)?.media).toMatchObject({ width: 1280, height: 720, still: expect.any(Blob) as Blob });
  expect(vi.getTimerCount()).toBe(0);
});

it('gives up on a video that the browser neither opens nor refuses', async () => {
  vi.useFakeTimers();
  onTestFinished(() => { vi.useRealTimers(); });
  browser({ duration: 5 });
  const src = vi.spyOn(HTMLMediaElement.prototype, 'src', 'set').mockImplementation(() => {});
  const reading = readVideo(mp4(1080, 1920), 'IMG_0042.MOV');
  await vi.waitFor(() => expect(src).toHaveBeenCalled());
  await vi.advanceTimersByTimeAsync(5_000);
  expect((await reading)?.media).toEqual({ kind: 'video', milliseconds: 65_000, width: 1080, height: 1920 });
});

it('leaves out a size that no server takes, and is nothing without a length', async () => {
  browser({});
  expect((await readVideo(mp4(9000, 300), 'wall.mp4'))?.media).toEqual({ kind: 'video', milliseconds: 65_000 });
  expect(await readVideo(new File(['words'], 'words.mp4'), 'words.mp4')).toBeUndefined();
  expect(await readVideo(new File(['words'], 'words.webm'), 'words.webm')).toBeUndefined();
});

it('makes a name that the server takes', () => {
  expect(videoName('Bildschirmaufnahme 2026-07-03 um 14.05.12.MOV')).toBe('Bildschirmaufnahme 2026-07-03 um 14-05-12.mov');
  // A Mac writes the dots of a letter as a sign of their own.
  expect(videoName('Fa\u0308hre.mp4')).toBe('Fähre.mp4');
  expect(videoName('🎉.webm')).toBe('-.webm');
  expect(videoName(' .mp4')).toBe('Video.mp4');
  expect(videoName('Aux.mp4')).toBe('Aux_.mp4');
  const long = videoName('ä'.repeat(200) + '.webm');
  expect(new TextEncoder().encode(long).length).toBeLessThanOrEqual(120);
  expect(long).toMatch(/^ä+\.webm$/u);
});

it.each([
  ['a WebM', '\x1aE\xdf\xa3\x01\0\0\0', 'trip.mp4', 'trip.webm'],
  ['an MP4', '\0\0\0\x18ftypmp42', 'trip.WebM', 'trip.mp4'],
  ['an MP4', '\0\0\0\x18ftypmp42', 'trip.m4v', 'trip.m4v'],
  ['an old MOV', '\0\0\0\x08wide', 'trip.mp4', 'trip.mov'],
])('gives %s the ending that the server expects, whatever someone called it', async (_, start, called, name) => {
  browser({ duration: 1 });
  const bytes = Uint8Array.from(start, letter => letter.charCodeAt(0));
  const film = new File([bytes, new Uint8Array(await mp4(640, 360).arrayBuffer())], called);
  expect((await readVideo(film, called, 1_000))?.file.name).toBe(name);
});
