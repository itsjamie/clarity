import { useEffect, useRef } from 'react';

import type { Capture } from '../session/capture-machine';

interface LocalStreamPreviewProps {
  capture: Capture;
}

export function LocalStreamPreview({ capture }: LocalStreamPreviewProps) {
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

  const placeholder = placeholderCopy(capture);
  return (
    <div
      className={`presenter-stage__preview${capture.kind === 'live' ? ' presenter-stage__preview--live' : ''}${capture.kind === 'paused' ? ' presenter-stage__preview--paused' : ''}`}
    >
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
