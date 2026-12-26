import { useEffect, useRef, type RefObject } from 'react';
import { wordsPicture } from '@/components/room/words-picture';

function resumeVideo(video: HTMLVideoElement) {
  const stream = video.srcObject;
  if (!video.ownerDocument.hidden && stream && video.paused) void video.play().catch(() => {
    // Some browsers require a gesture even for a muted stream.
    if (video.srcObject === stream && video.paused) video.controls = true;
  });
}

/** Plays the picture of a shared screen. The browser pauses it in a hidden tab,
 * so it goes on when the tab is back. Its sound plays elsewhere. */
export function SharedScreen({ track, words = '', video, label, onPicture }: {
  /** Without one the words take its place, in the same shape. */
  track: MediaStreamTrack | undefined; words?: string;
  video: RefObject<HTMLVideoElement | null>; label: string;
  /** There is a picture now, or it has another shape: width through height. */
  onPicture?: (track: MediaStreamTrack, ratio: number) => void;
}) {
  const shape = useRef(16 / 9);
  const standIn = track ? undefined : words;
  useEffect(() => {
    const element = video.current!;
    // Only at the end, because a window of the browser closes with its video.
    return () => { element.srcObject = null; };
  }, [video]);
  useEffect(() => {
    const element = video.current!;
    const doc = element.ownerDocument;
    const Controller = doc.defaultView?.AbortController ?? AbortController;
    const controller = new Controller();
    const { signal } = controller;
    const resume = () => resumeVideo(element);
    const made = standIn === undefined ? undefined : wordsPicture(standIn, shape.current);
    const look = () => {
      const { videoWidth, videoHeight } = element;
      if (!track || !videoWidth || !videoHeight) return;
      shape.current = videoWidth / videoHeight;
      onPicture?.(track, shape.current);
    };
    element.addEventListener('loadeddata', look, { signal });
    element.addEventListener('resize', look, { signal });
    doc.addEventListener('visibilitychange', resume, { signal });
    element.srcObject = made?.stream ?? new MediaStream([track!]);
    resume();
    return () => {
      controller.abort();
      element.controls = false;
      made?.stop();
    };
  }, [onPicture, standIn, track, video]);
  return <video ref={video} muted autoPlay playsInline aria-label={label} />;
}
