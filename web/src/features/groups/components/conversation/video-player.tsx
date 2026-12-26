import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type RefObject } from 'react';
import { useStageBar } from '@/components/room/use-stage-bar';
import { IconButton } from '@/components/ui/button';
import { Popover } from '@/components/ui/popover';
import { Slider } from '@/components/ui/slider';
import { useFullScreen } from '@/hooks/use-full-screen';
import { useGroupsSession } from '../../session/groups-context';
import { lengthOf, playTime } from '../../session/media-words';
import { useTabStop } from './tab-stop';
import { save } from './use-file';

interface VideoPlayerProps {
  file: Blob;
  name: string;
  milliseconds: number;
  /** Someone pressed play to get here, so it starts by itself. */
  wanted?: boolean;
  /** Where it begins, and where it was when it went away. */
  place?: RefObject<number>;
  /** This browser cannot show it. */
  onForeign?: () => void;
}

/** How far an arrow key goes, in seconds. */
const STEP = 5;
/** How loud the last video was. The next one is the same. */
let loudness = 1;

/** The browser wants a press first. The play button is there for it. */
function ignore() {}

/** Plays a video that is here as a whole. The controls lie over the picture and
 * show what the element says about itself. */
export function VideoPlayer({ file, name, milliseconds, wanted = false, place, onForeign }: VideoPlayerProps) {
  const { playing, media: { preferences } } = useGroupsSession();
  const box = useRef<HTMLDivElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const controls = useRef<HTMLDivElement>(null);
  const switcher = useRef<HTMLButtonElement>(null);
  const finger = useRef(false);
  const over = useRef<() => void>(undefined);
  const [full, toggleFull] = useFullScreen(box, video);
  const [now, setNow] = useState({ paused: true, ended: false, at: 0, volume: loudness });
  const { hidden, tap } = useStageBar(!now.paused, controls, box);
  const tabIndex = useTabStop();
  const seconds = milliseconds / 1000;
  const length = lengthOf(milliseconds);

  const look = () => {
    const { paused, ended, currentTime: at, volume, muted } = video.current!;
    setNow({ paused, ended, at, volume: muted ? 0 : volume });
    if (place) place.current = ended ? 0 : at;
  };
  const pause = useCallback(() => video.current?.pause(), []);
  const toggle = () => {
    if (video.current?.paused) void video.current.play().catch(ignore);
    else pause();
  };
  const seek = (at: number) => {
    video.current!.currentTime = Math.min(seconds, Math.max(0, at));
    look();
  };

  useEffect(() => {
    const element = video.current!;
    const address = URL.createObjectURL(file);
    element.src = address;
    element.volume = loudness;
    // It may be private, so without the speakers that someone chose it is silent.
    if (preferences.output) void element.setSinkId?.(preferences.output).catch(() => { element.muted = true; });
    if (place?.current) element.currentTime = place.current;
    if (wanted) {
      // The keyboard goes on here, unless it moved on while the file loaded.
      if (document.activeElement === document.body) switcher.current?.focus({ preventScroll: true });
      void element.play().catch(ignore);
    }
    return () => {
      over.current?.();
      element.removeAttribute('src');
      element.load();
      URL.revokeObjectURL(address);
    };
  }, [file, place, preferences, wanted]);

  const keyDown = (event: KeyboardEvent) => {
    const from = event.target as Element;
    if (from.closest('[popover]')) return;
    const slides = from.matches('input');
    // A button takes these two for itself.
    if (event.key === ' ' || event.key === 'Enter') {
      if (!slides && from !== box.current) return;
      toggle();
    } else if (event.key === 'ArrowLeft' && !slides) seek(now.at - STEP);
    else if (event.key === 'ArrowRight' && !slides) seek(now.at + STEP);
    else return;
    event.preventDefault();
  };
  return (
    <div ref={box} className="video-player" tabIndex={-1} data-quiet={hidden || undefined} onKeyDown={keyDown}
      onPointerDown={event => { finger.current = event.pointerType === 'touch'; }}
      onClick={event => { if (!controls.current!.contains(event.target as Node)) (finger.current ? tap : toggle)(); }}
      onDoubleClick={event => { if (!finger.current && !controls.current!.contains(event.target as Node)) toggleFull(); }}>
      <video ref={video} playsInline preload="auto" onError={onForeign}
        onLoadedMetadata={({ currentTarget: { videoWidth } }) => {
          // A browser that knows only the sound would play it over nothing.
          if (videoWidth) look();
          else onForeign?.();
        }}
        onPlay={() => {
          over.current = playing.begin(pause);
          look();
        }}
        onPause={() => {
          over.current?.();
          look();
        }}
        onEnded={look} onTimeUpdate={look} onVolumeChange={look} />
      <div ref={controls} className="video-player__controls">
        <Slider label="Position" hideLabel value={now.at} max={seconds} step={0.1} keyStep={STEP} tabIndex={tabIndex} onChange={seek}
          format={at => playTime(at) + ' of ' + length} />
        <div className="video-player__buttons">
          <IconButton ref={switcher} icon={now.paused ? 'play' : 'pause'} label={now.paused ? 'Play' : 'Pause'} tooltipSide="top" tabIndex={tabIndex} onClick={toggle} />
          <span className="video-player__time" aria-hidden="true"><span>{now.ended ? length : playTime(now.at)}</span><span>/ {length}</span></span>
          <Popover label="Volume" side="top" align="end" width={200}
            trigger={props => <IconButton {...props} icon={now.volume ? 'speaker' : 'speaker-off'} label="Volume" tooltipSide="top" tabIndex={tabIndex} />}>
            <Slider label="Volume" value={Math.round(now.volume * 100)} format={value => value + '%'} onChange={value => {
              const element = video.current!;
              element.volume = loudness = value / 100;
              element.muted = !value;
            }} />
          </Popover>
          <IconButton icon="download" label={'Download ' + name} tooltipSide="top" tabIndex={tabIndex} onClick={() => save(file, name)} />
          <IconButton icon={full ? 'collapse' : 'expand'} label={full ? 'Leave full screen' : 'Full screen'} tooltipSide="top" tabIndex={tabIndex} onClick={() => {
            toggleFull();
            // Space and the arrows go to the video there, and not to this button.
            box.current?.focus({ preventScroll: true });
          }} />
        </div>
      </div>
    </div>
  );
}
