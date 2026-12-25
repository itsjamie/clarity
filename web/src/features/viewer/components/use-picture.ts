import { useEffect, useReducer, useRef, type Dispatch, type RefObject } from 'react';

import { wordsPicture } from '@/components/room/words-picture';
import { loadAppSettings, saveAppSettings } from '@/lib/settings/app-settings';

import { NO_PICTURE, pictureTransition, type PictureEvent } from './picture-machine';
import { savedSound, viewerSoundTransition, type ViewerSoundEvent } from './viewer-sound-machine';

/** A frame shows by now, or none is on its way and the one on screen is the newest there is. */
const FRAME_MS = 1_000;

/**
 * Plays the shared stream in a video element, which is on the page while this viewer is `inside`.
 * `live` is whether anything is shared: the element keeps its last frame when that ends, and it must
 * not pass for a picture. `words` take the place of the stream while a window of the browser shows
 * the element and nothing is shared.
 */
export function usePicture(
  video: RefObject<HTMLVideoElement | null>, stream: MediaStream | null, words: string | null,
  inside: boolean, live: boolean, onFrame: (stream: MediaStream) => void,
) {
  const [picture, sendPicture] = useReducer(pictureTransition, NO_PICTURE);
  const [sound, sendSound] = useReducer(viewerSoundTransition, null, () => savedSound(loadAppSettings()));
  /** Width through height of the last picture. */
  const shape = useRef(16 / 9);
  const framed = useRef(onFrame);
  framed.current = onFrame;

  useEffect(() => {
    if (!video.current) return;
    video.current.muted = sound.kind !== 'on';
    video.current.volume = sound.volume / 100;
  }, [inside, sound, video]);

  useEffect(() => {
    const element = video.current;
    if (!element) return;
    if (words !== null) {
      const standIn = wordsPicture(words, shape.current);
      element.srcObject = standIn.stream;
      void element.play().catch(() => undefined);
      return standIn.stop;
    }
    element.srcObject = stream;
    if (stream) void play(element, stream, sendPicture, sendSound);
  }, [inside, stream, video, words]);

  useEffect(() => {
    const element = video.current;
    sendPicture({ kind: 'given', stream: live ? stream : null });
    if (!element || !stream || !live) return;
    const look = () => {
      if (element.srcObject !== stream || element.paused || element.videoWidth === 0) return;
      shape.current = element.videoWidth / element.videoHeight;
      sendPicture({ kind: 'frame', stream, width: element.videoWidth, height: element.videoHeight });
      framed.current(stream);
    };
    const abort = new AbortController();
    for (const type of ['playing', 'resize']) element.addEventListener(type, look, { signal: abort.signal });
    const ticket = element.requestVideoFrameCallback?.(look);
    const timer = window.setTimeout(look, FRAME_MS);
    return () => {
      abort.abort();
      window.clearTimeout(timer);
      if (ticket !== undefined) element.cancelVideoFrameCallback(ticket);
    };
  }, [inside, live, stream, video]);

  /** The viewer's own choice, so it holds for the next room too. */
  const changeSound = (event: ViewerSoundEvent) => {
    const next = viewerSoundTransition(sound, event);
    sendSound(event);
    saveAppSettings({ viewerMuted: next.kind === 'muted', viewerVolume: next.volume });
  };

  /** Starts a held picture. Call it from the press the browser is waiting for. */
  const watch = () => {
    if (!video.current || !stream) return;
    if (sound.kind === 'blocked') {
      video.current.muted = false;
      sendSound({ kind: 'toggle' });
    }
    void play(video.current, stream, sendPicture, sendSound);
  };

  return { picture, sound, changeSound, watch };
}

async function play(
  element: HTMLVideoElement,
  stream: MediaStream,
  sendPicture: Dispatch<PictureEvent>,
  sendSound: Dispatch<ViewerSoundEvent>,
): Promise<void> {
  let refused = await isRefused(element);
  // Without a press on this page browsers play nothing aloud. Silent is better than nothing.
  if (refused && !element.muted) {
    element.muted = true;
    sendSound({ kind: 'blocked' });
    refused = await isRefused(element);
  }
  sendPicture({ kind: refused ? 'refused' : 'started', stream });
}

/** Whether the browser wants a press first. Being overtaken by another stream is no refusal. */
async function isRefused(element: HTMLVideoElement): Promise<boolean> {
  try {
    await element.play();
    return false;
  } catch (error) {
    return error instanceof DOMException && error.name === 'NotAllowedError';
  }
}
