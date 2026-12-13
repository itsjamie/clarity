import { useEffect, useRef } from 'react';

import type { Capture } from '../session/capture-machine';

import type { PointerState } from '@/lib/webrtc/pointer-machine';
import { StagePointer } from '@/components/room/stage-pointer';

import { changedFraction, classifyContent, type Content } from '../media/content-machine';

interface LocalStreamPreviewProps {
  adaptiveMotion: boolean;
  pointer: PointerState;
  capture: Capture;
}

export function LocalStreamPreview({ capture, pointer, adaptiveMotion }: LocalStreamPreviewProps) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const stream = capture.kind === 'live' ? capture.stream : null;

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    video.srcObject = stream;
    if (stream) void video.play().catch(() => undefined);
    return () => {
      video.srcObject = null;
    };
  }, [stream]);

  useEffect(() => {
    const video = videoRef.current;
    const track = stream?.getVideoTracks()[0];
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

  const placeholder = placeholderCopy(capture);
  return (
    <div
      className={`presenter-stage__preview${capture.kind === 'live' ? ' presenter-stage__preview--live' : ''}${capture.kind === 'paused' ? ' presenter-stage__preview--paused' : ''}`}
    >
      {stream && pointer.kind === 'visible' && (
        <StagePointer videoRef={videoRef} mode="fit" pointer={pointer} />
      )}
      {stream ? (
        <video
          ref={videoRef}
          className="presenter-stage__video"
          aria-label="Local preview of the shared screen"
          autoPlay
          muted
          playsInline
        />
      ) : (
        <div className="presenter-stage__placeholder">
          <strong>{placeholder.title}</strong>
          <span>{placeholder.detail}</span>
        </div>
      )}
      {capture.kind === 'live' || capture.kind === 'paused' ? (
        <span className={`presenter-stage__live-badge${capture.kind === 'paused' ? ' presenter-stage__live-badge--paused' : ''}`}>
          <i aria-hidden="true" /> {capture.kind === 'paused' ? 'Paused' : 'Live'}
        </span>
      ) : null}
    </div>
  );
}

function placeholderCopy(capture: Capture): { title: string; detail: string } {
  switch (capture.kind) {
    case 'acquiring':
      return {
        title: 'Choosing a source',
        detail: 'Pick a screen, window, or tab in the browser dialog.',
      };
    case 'suspending':
      return capture.target === 'paused'
        ? { title: 'Pausing', detail: 'Releasing the capture.' }
        : { title: 'Stopping', detail: 'Releasing the capture.' };
    case 'paused':
      return {
        title: 'Sharing paused',
        detail: 'Viewers remain connected. Choose a source to resume.',
      };
    default:
      return {
        title: 'Screen preview',
        detail: 'Viewers see this feed after sharing starts.',
      };
  }
}
