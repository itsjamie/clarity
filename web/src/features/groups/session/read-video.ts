import { readMp4 } from '@/lib/media/mp4';
import { indexed } from '@/lib/media/webm';
import type { MediaFacts } from './file-machine';

/** What the server takes: the length, a side, the still and a name. */
const LONGEST = 6 * 3_600_000;
const SIDE = 8192;
const STILL_BYTES = 256 * 1024;
const NAME_BYTES = 120;
/** The server keeps a still of this size, so a larger one would be for nothing. */
const STILL_SIDE = 640;
/** A video that the browser neither opens nor refuses in this time goes
 * without a still. In a tab that nobody looks at, Chrome opens none until they
 * come back, so only the time on screen counts. */
const PATIENCE = 5_000;

/** Gets a video ready to go out: its length, its size and a still, and an index
 * if it has none. Nothing comes back for one that says nothing about itself.
 * What this browser cannot play still goes, without a still. A recording may
 * have ended with nothing moving, and its file does not know that, so it can
 * say how long it was. */
export async function readVideo(chosen: Blob, chosenName: string, atLeast = 0): Promise<{ file: File; media: MediaFacts } | undefined> {
  const name = videoName(chosenName, await endingOf(chosen));
  const recorded = name.endsWith('.webm') ? await indexed(chosen, atLeast).catch(() => undefined) : undefined;
  const video = recorded?.file ?? chosen;
  const seen = await look(video);
  const facts = { ...await readMp4(video).catch(() => undefined), ...recorded, ...seen };
  const milliseconds = Math.round(Math.min(LONGEST, facts.milliseconds ?? atLeast));
  if (!(milliseconds >= 1)) return;
  const { width = 0, height = 0 } = facts;
  const shown = Math.min(width, height) >= 1 && Math.max(width, height) <= SIDE;
  return {
    file: new File([video], name),
    media: { kind: 'video', milliseconds, ...(shown && { width, height }), ...(seen?.still && { still: seen.still }) },
  };
}

/** The endings that the server takes for a file that starts like this. It looks
 * inside, and someone may have changed only the name. */
async function endingOf(file: Blob) {
  const start = String.fromCharCode(...new Uint8Array(await file.slice(0, 8).arrayBuffer()));
  if (start.startsWith('\x1aE\xdf\xa3')) return ['.webm'];
  if (start.endsWith('ftyp')) return ['.mp4', '.m4v', '.mov'];
  return /(?:moov|mdat|wide|free)$/u.test(start) ? ['.mov'] : [];
}

/** The name as the server takes it, with one of these endings. A Mac puts the
 * time with dots into the name of a recording, and writes an accent as a letter
 * of its own. Windows keeps a few names for devices. */
export function videoName(name: string, endings: string[] = []) {
  const at = name.lastIndexOf('.');
  const own = name.slice(at).toLowerCase();
  const ending = endings.includes(own) ? own : endings[0] ?? own;
  let stem = name.slice(0, at).normalize('NFC').replace(/[^\p{Alphabetic}\p{N} _()-]+/gu, '-').trim();
  while (new TextEncoder().encode(stem + ending).length > NAME_BYTES) stem = [...stem].slice(0, -1).join('').trimEnd();
  if (/^(?:con|prn|aux|nul|(?:com|lpt)\p{N})$/iu.test(stem)) stem += '_';
  return (stem || 'Video') + ending;
}

/** Opens a video as if to play it. */
async function look(file: Blob) {
  const video = document.createElement('video');
  const url = URL.createObjectURL(file);
  try {
    video.muted = video.playsInline = true;
    video.preload = 'auto';
    video.src = url;
    await event(video, 'loadedmetadata');
    const { videoWidth: width, videoHeight: height, duration } = video;
    // Only its sound plays here.
    if (!width || !Number.isFinite(duration)) return;
    return { milliseconds: duration * 1000, width, height, still: await stillOf(video).catch(() => undefined) };
  } catch {
    return undefined;
  } finally {
    video.removeAttribute('src');
    video.load();
    URL.revokeObjectURL(url);
  }
}

/** A picture from close to the start. The very first one is often black. */
async function stillOf(video: HTMLVideoElement) {
  video.currentTime = Math.min(1, video.duration / 2);
  await event(video, 'seeked');
  const scale = Math.min(1, STILL_SIDE / Math.max(video.videoWidth, video.videoHeight));
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(video.videoWidth * scale));
  canvas.height = Math.max(1, Math.round(video.videoHeight * scale));
  canvas.getContext('2d')!.drawImage(video, 0, 0, canvas.width, canvas.height);
  for (const quality of [0.8, 0.4]) {
    const still = await new Promise<Blob | null>(done => canvas.toBlob(done, 'image/jpeg', quality));
    if (still && still.size <= STILL_BYTES) return still;
  }
}

async function event(video: HTMLVideoElement, name: 'loadedmetadata' | 'seeked') {
  const over = new AbortController();
  const { signal } = over;
  let timer: number | undefined;
  await new Promise<void>((resolve, reject) => {
    const give = () => reject(new Error('The browser does not play it.'));
    const count = () => {
      window.clearTimeout(timer);
      if (!document.hidden) timer = window.setTimeout(give, PATIENCE);
    };
    count();
    document.addEventListener('visibilitychange', count, { signal });
    video.addEventListener(name, () => resolve(), { signal });
    video.addEventListener('error', give, { signal });
  }).finally(() => {
    window.clearTimeout(timer);
    over.abort();
  });
}
