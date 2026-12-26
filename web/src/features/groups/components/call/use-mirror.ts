import { useEffect, useReducer, type RefObject } from 'react';
import type { ShareSource } from '@/features/voice/share-publisher';
import { answer, code, holdsPage, late, looks, mirrorTransition } from './mirror-machine';

/** Between two looks at the picture, in milliseconds. */
const PAUSE = 80;

type Display = Screen & { isExtended?: boolean; availLeft?: number; availTop?: number };

/** What was found before, by display. The next preview of the same source shows at once. */
const known = new WeakMap<MediaStreamTrack, Map<string, boolean>>();

/** A window or a tab is this one or not, wherever it stands. A display is only
 * ours while this window stands on it. */
function placeOf(surface: ShareSource['surface']) {
  if (surface === 'window' || surface === 'browser') return surface;
  const { availLeft, availTop, width, height } = window.screen as Display;
  return [availLeft, availTop, width, height].join();
}

function knownAnswer({ track, surface }: ShareSource, at: string) {
  // With one display, a shared screen always has this page on it.
  return surface === 'monitor' && (window.screen as Display).isExtended === false ? true : known.get(track)?.get(at);
}

/** Finds out whether `video`, which plays what you share, has this page in it.
 * Until then `cover` lies over the video and blinks. */
export function useMirror(source: ShareSource, video: RefObject<HTMLVideoElement | null>, cover: RefObject<HTMLElement | null>) {
  const { track, surface } = source;
  const [{ kind, at }, dispatch] = useReducer(mirrorTransition, source, () => {
    const at = placeOf(surface);
    return answer(at, knownAnswer(source, at));
  });

  useEffect(() => {
    if (kind !== 'looking') return;
    const controller = new AbortController();
    void search(video.current!, cover.current!, controller.signal).then(mirror => {
      if (mirror === undefined) return;
      const answers = known.get(track) ?? new Map<string, boolean>();
      known.set(track, answers.set(at, mirror));
      dispatch({ kind: 'found', at, mirror });
    });
    return () => controller.abort();
  }, [at, cover, kind, track, video]);

  useEffect(() => {
    // No event tells that a window went to another display.
    const timer = window.setInterval(() => {
      const at = placeOf(surface);
      dispatch({ kind: 'moved', at, known: knownAnswer({ track, surface } as ShareSource, at) });
    }, 2000);
    return () => window.clearInterval(timer);
  }, [surface, track]);

  return kind;
}

/** Nothing once it was given up. */
async function search(video: HTMLVideoElement, cover: HTMLElement, signal: AbortSignal): Promise<boolean | undefined> {
  const canvas = document.createElement('canvas');
  for (;;) {
    if (video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA) await next(video, 'loadeddata', signal);
    if (document.hidden) await next(document, 'visibilitychange', signal);
    if (signal.aborted) return undefined;
    if (document.hidden) continue;
    canvas.width = 480;
    canvas.height = Math.max(1, Math.round(480 * video.videoHeight / video.videoWidth));
    const context = canvas.getContext('2d', { willReadFrequently: true });
    if (!context) return false;
    const frames: Uint8Array[] = [];
    while (frames.length < code.length * looks + late && !document.hidden) {
      cover.toggleAttribute('data-lit', code[Math.floor(frames.length / looks)] ?? false);
      await new Promise(resolve => { window.setTimeout(resolve, PAUSE); });
      if (signal.aborted) return undefined;
      context.drawImage(video, 0, 0, canvas.width, canvas.height);
      const { data } = context.getImageData(0, 0, canvas.width, canvas.height);
      // Green is enough for the brightness of a gray.
      frames.push(Uint8Array.from({ length: data.length / 4 }, (_, point) => data[4 * point + 1]!));
    }
    // A hidden page is not drawn, so what was seen until then says nothing.
    if (!document.hidden) return holdsPage(frames);
  }
}

function next(target: EventTarget, event: string, signal: AbortSignal) {
  return new Promise<void>(resolve => {
    if (signal.aborted) return resolve();
    target.addEventListener(event, () => resolve(), { once: true, signal });
    signal.addEventListener('abort', () => resolve(), { once: true });
  });
}
