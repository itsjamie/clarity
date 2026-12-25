import {
  useLayoutEffect, useRef,
  type CSSProperties, type Dispatch, type KeyboardEvent, type MouseEvent, type PointerEvent, type RefObject,
  type UIEvent,
} from 'react';

import { StagePointer } from '@/components/room/stage-pointer';
import { framePoint } from '@/components/room/video-geometry';
import type { PointerState } from '@/lib/webrtc/pointer-machine';

import type { Framing, FramingEvent } from './framing-machine';

/** Someone drawing sends no more than this. */
const DRAW_MS = 80;

const ARROWS: Partial<Record<string, readonly [number, number]>> = {
  ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1],
};

interface ViewerPictureProps {
  video: RefObject<HTMLVideoElement | null>;
  /** The picture's own size, or `null` while there is none. */
  size: { width: number; height: number } | null;
  /** A message lies over it. */
  covered: boolean;
  framing: Framing;
  onFraming: Dispatch<FramingEvent>;
  /** What others point at. */
  pointer: PointerState;
  /** Presses point at something for everyone, and do not zoom. */
  pointing: boolean;
  onPoint: (x: number, y: number) => void;
  onFullscreen: () => void;
}

/**
 * The shared screen. A click shows it at its actual size around that spot and another goes back, a
 * double click fills the screen, and Shift points at something for everyone.
 */
export function ViewerPicture({
  video, size, covered, framing, onFraming, pointer, pointing, onPoint, onFullscreen,
}: ViewerPictureProps) {
  const viewport = useRef<HTMLDivElement>(null);
  /** What is in the middle of the stage, from 0 to 1 each way. It stays there through a zoom. */
  const middle = useRef({ x: 0.5, y: 0.5 });
  const press = useRef({ touch: false, drawnAt: -Infinity });
  const usable = size !== null && !covered;
  const mode = framing.kind;
  const zoom = framing.kind === 'actual' ? framing.zoom : 1;

  useLayoutEffect(() => {
    const box = viewport.current;
    const picture = video.current;
    if (!box || !picture || mode !== 'actual') return;
    box.scrollLeft = middle.current.x * picture.clientWidth - box.clientWidth / 2;
    box.scrollTop = middle.current.y * picture.clientHeight - box.clientHeight / 2;
  }, [mode, video, zoom]);
  const scrolled = ({ currentTarget: box }: UIEvent<HTMLElement>) => {
    const picture = video.current;
    if (!picture || mode !== 'actual') return;
    middle.current = {
      x: (box.scrollLeft + box.clientWidth / 2) / picture.clientWidth,
      y: (box.scrollTop + box.clientHeight / 2) / picture.clientHeight,
    };
  };

  /** Whether a press shows something to the others instead. */
  const points = (event: MouseEvent) => pointing || event.shiftKey;
  const at = (event: MouseEvent<HTMLVideoElement>) =>
    framePoint(event.currentTarget, mode, event.clientX, event.clientY);
  const point = (event: MouseEvent<HTMLVideoElement>) => {
    const to = at(event);
    if (to) onPoint(to.x, to.y);
  };

  const draw = (event: PointerEvent<HTMLVideoElement>) => {
    if (!usable || !points(event) || event.buttons !== 1) return;
    if (event.timeStamp - press.current.drawnAt < DRAW_MS) return;
    press.current.drawnAt = event.timeStamp;
    point(event);
  };
  const click = (event: MouseEvent<HTMLVideoElement>) => {
    if (!usable) return;
    if (points(event)) {
      event.stopPropagation();
      return point(event);
    }
    // A finger shows and hides the controls instead. The second click belongs to a double click.
    if (press.current.touch || event.detail > 1) return;
    const to = at(event);
    if (!to) return;
    viewport.current?.focus({ preventScroll: true });
    if (mode !== 'actual') middle.current = to;
    onFraming({ kind: 'pressed' });
  };
  const doubleClick = (event: MouseEvent) => {
    if (!usable || points(event)) return;
    // Undoes the first click of the two.
    if (!press.current.touch) onFraming({ kind: 'pressed' });
    onFullscreen();
  };
  const key = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!usable || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
    if (event.key === 'Enter' || (event.key === ' ' && !event.shiftKey)) {
      event.preventDefault();
      if (event.repeat || !video.current) return;
      const box = event.currentTarget.getBoundingClientRect();
      const center = framePoint(video.current, mode, box.left + box.width / 2, box.top + box.height / 2);
      if (!center) return;
      if (pointing || event.shiftKey) return onPoint(center.x, center.y);
      if (mode !== 'actual') middle.current = center;
      return onFraming({ kind: 'pressed' });
    }
    const direction = ARROWS[event.key];
    if (mode !== 'actual' || !direction) return;
    event.preventDefault();
    const distance = event.shiftKey ? 160 : 48;
    event.currentTarget.scrollBy({
      left: direction[0] * distance, top: direction[1] * distance,
      behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth',
    });
  };

  return (
    <div
      ref={viewport}
      role="group"
      aria-label="Shared screen"
      aria-keyshortcuts={usable ? 'Enter Space Shift+Enter' : undefined}
      aria-description={usable ? [
        pointing ? 'Press Enter to point at the center of your view.' : 'Press Enter to zoom or go back. Shift+Enter points at the center.',
        mode === 'actual' && 'Use the arrow keys to move around.',
      ].filter(Boolean).join(' ') : undefined}
      tabIndex={usable ? 0 : -1}
      className="viewer-picture"
      data-mode={mode}
      data-shown={size ? '' : undefined}
      data-covered={covered || undefined}
      data-pointing={pointing || undefined}
      onKeyDown={key}
      onScroll={scrolled}
    >
      <video
        ref={video}
        playsInline
        style={mode === 'actual' && size
          ? { '--width': `${size.width * zoom}px`, '--height': `${size.height * zoom}px` } as CSSProperties
          : undefined}
        onPointerDown={(event) => { press.current.touch = event.pointerType === 'touch'; }}
        onPointerMove={draw}
        onClick={click}
        onDoubleClick={doubleClick}
      />
      {usable && pointer.kind === 'visible' && <StagePointer videoRef={video} mode={mode} pointer={pointer} />}
    </div>
  );
}
