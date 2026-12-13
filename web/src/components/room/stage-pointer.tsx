import { useLayoutEffect, useRef, type RefObject } from 'react';
import type { PointerState } from '@/lib/webrtc/pointer-machine';

import { contentBox, type DisplayMode } from './video-geometry';


export function StagePointer({ pointer, videoRef, mode }: {
  pointer: Extract<PointerState, { kind: 'visible' }>;
  videoRef: RefObject<HTMLVideoElement | null>;
  mode: DisplayMode;
}) {
  const overlay = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const video = videoRef.current;
    const layer = overlay.current;
    if (!video || !layer) return;
    const place = () => {
      if (!video.videoWidth || !video.videoHeight) return;
      const box = contentBox(video, mode);
      layer.style.left = video.offsetLeft + box.left + 'px';
      layer.style.top = video.offsetTop + box.top + 'px';
      layer.style.width = box.width + 'px';
      layer.style.height = box.height + 'px';
    };
    place();
    const observer = new ResizeObserver(place);
    observer.observe(video);
    video.addEventListener('resize', place);
    return () => {
      observer.disconnect();
      video.removeEventListener('resize', place);
    };
  }, [mode, videoRef, pointer]);

  return (
    <div ref={overlay} style={{ position: 'absolute', pointerEvents: 'none', zIndex: 1 }}>
      {pointer.trail.length > 1 && (
        <svg width="100%" height="100%" viewBox="0 0 65535 65535" preserveAspectRatio="none" aria-hidden="true">
          <polyline points={pointer.trail.map(({ x, y }) => x + ',' + y).join(' ')}
            stroke="#ff4d60" strokeWidth="3" strokeLinejoin="round" fill="none" vectorEffect="non-scaling-stroke" />
        </svg>
      )}
      <span className="viewer-pointer" style={{
        left: pointer.marker.x / 65535 * 100 + '%', top: pointer.marker.y / 65535 * 100 + '%',
      }}>{pointer.marker.name}</span>
    </div>
  );
}
