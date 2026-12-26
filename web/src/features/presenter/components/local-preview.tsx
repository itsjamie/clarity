import { useEffect, useRef } from 'react';

import { StagePointer } from '@/components/room/stage-pointer';
import type { PointerState } from '@/lib/webrtc/pointer-machine';

import { changedFraction, classifyContent, type Content } from '../media/content-machine';

interface LocalPreviewProps {
  stream: MediaStream;
  pointer: PointerState;
  /** Look at the picture to tell text from motion, and give the encoder the better hint. */
  adaptiveMotion: boolean;
}

/** What the others see. */
export function LocalPreview({ stream, pointer, adaptiveMotion }: LocalPreviewProps) {
  const videoRef = useRef<HTMLVideoElement>(null);

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    video.srcObject = stream;
    void video.play().catch(() => undefined);
    return () => { video.srcObject = null; };
  }, [stream]);

  useEffect(() => {
    const video = videoRef.current;
    const track = stream.getVideoTracks()[0];
    if (!video || !track || !adaptiveMotion || !('contentHint' in track)) return;
    const canvas = document.createElement('canvas');
    canvas.width = 32;
    canvas.height = 18;
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    if (!ctx) return;
    const original = track.contentHint;
    let state: Content = { kind: 'motion', still: 0 };
    let prior: Uint8ClampedArray | undefined;
    const timer = window.setInterval(() => {
      if (video.srcObject !== stream || track.readyState !== 'live' || video.readyState < 2) return;
      try {
        ctx.drawImage(video, 0, 0, 32, 18);
        const current = ctx.getImageData(0, 0, 32, 18).data;
        if (prior) {
          const next = classifyContent(state, changedFraction(prior, current));
          if (next.kind !== state.kind) track.contentHint = next.kind;
          state = next;
        }
        prior = current;
      } catch {
        window.clearInterval(timer);
        track.contentHint = original;
      }
    }, 500);
    return () => {
      window.clearInterval(timer);
      track.contentHint = original;
    };
  }, [adaptiveMotion, stream]);

  return (
    <div className="presenter-preview">
      <video
        ref={videoRef}
        aria-label="Local preview of the shared screen"
        autoPlay
        muted
        playsInline
        disablePictureInPicture
      />
      {pointer.kind === 'visible' && <StagePointer videoRef={videoRef} mode="fit" pointer={pointer} />}
    </div>
  );
}
