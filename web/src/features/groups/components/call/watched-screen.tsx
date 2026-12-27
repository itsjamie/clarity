import { useCallback, useEffect, useRef, useState } from 'react';
import { IconButton } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { Popover } from '@/components/ui/popover';
import { Slider } from '@/components/ui/slider';
import { Spinner } from '@/components/ui/spinner';
import type { StatRow } from '@/components/room/metric-rows';
import { StatRows } from '@/components/room/room-stats';
import { SaveBandwidth } from '@/components/room/save-bandwidth';
import { useStageBar } from '@/components/room/use-stage-bar';
import type { VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';
import { useFullScreen } from '@/hooks/use-full-screen';
import { formatBitrate, formatPercent, formatResolution } from '@/utils/format';
import { useGroups } from '../../session/groups-context';
import { MicButtons } from './mic-buttons';
import { SharePill } from './person-state';
import { openScreenWindow } from './open-screen-window';
import { ScreenWindow } from './screen-window';
import { floating, freeCorner, type ScreenWindows, type WindowEvent } from './screen-window-machine';
import { SharedScreen } from './shared-screen';
import { placed, type Box } from './stage-layout';

type Screen = VoiceSnapshot['screens'][number];

const limits = { speech: 'Smaller, so voices stay clear', video: 'Smaller, because video got lost' } as const;

/** The browser says no when it wants a press first. The view then stays as it is. */
function ignore() {}

/** A screen that someone in the call shares and that you chose to watch. The
 * picture has all of the space, and the tools lie over it while you need them. */
export function WatchedScreen({ engine, snapshot, screen, box, windows, onPopped, onShape }: {
  engine: VoiceEngine; snapshot: VoiceSnapshot; screen: Screen;
  /** Where the picture goes. There is no place while it has its own window. */
  box?: Box;
  windows: ScreenWindows; onPopped: (event: WindowEvent) => void;
  onShape: (id: string, ratio: number) => void;
}) {
  const { nameOf } = useGroups();
  const { id, identity, track, paused, quality } = screen;
  const place = windows.get(id);
  const popped = floating(place);
  const popup = place?.kind === 'popup' ? place : undefined;
  const name = nameOf(snapshot.participants.find(entry => entry.identity === identity)?.name ?? identity);
  const figure = useRef<HTMLElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const tools = useRef<HTMLDivElement>(null);
  const finger = useRef(false);
  const [full, toggleFull] = useFullScreen(figure, video);
  /** The track whose picture has arrived. */
  const [seen, see] = useState<MediaStreamTrack>();
  const cut = snapshot.path === 'interrupted';
  const message = paused ? 'Screen paused' : cut ? 'Reconnecting the picture…'
    : !track || seen !== track ? 'Waiting for the picture…' : undefined;
  // Its own window stays open while there is no picture, and says why.
  const shows = !popup && (!!popped || (!!track && !paused));
  // Without a picture they are in nobody's way, and they say whose screen it is.
  const { hidden, tap } = useStageBar(!message, tools, figure);
  const picture = useCallback((of: MediaStreamTrack, ratio: number) => {
    see(of);
    onShape(id, ratio);
  }, [id, onShape]);

  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const enter = () => {
      if (document.fullscreenElement === figure.current) void document.exitFullscreen().catch(ignore);
      onPopped({ kind: 'open', id, place: { kind: 'native', host: element } });
    };
    const leave = () => onPopped({ kind: 'back', id, host: element });
    element.addEventListener('enterpictureinpicture', enter);
    element.addEventListener('leavepictureinpicture', leave);
    return () => {
      element.removeEventListener('enterpictureinpicture', enter);
      element.removeEventListener('leavepictureinpicture', leave);
      if (document.pictureInPictureElement === element) void document.exitPictureInPicture().catch(ignore);
      leave();
    };
  }, [id, onPopped, shows]);

  useEffect(() => {
    if (!place || place.kind === 'native') return;
    const { host } = place;
    const back = () => onPopped({ kind: 'back', id, host });
    if (place.kind === 'blocked') {
      const timer = window.setTimeout(back, 5000);
      return () => { window.clearTimeout(timer); back(); };
    }
    const child = place.host;
    const close = () => { if (!child.closed) child.close(); };
    child.addEventListener('pagehide', back);
    window.addEventListener('pagehide', close);
    // A closed or crashed window need not deliver pagehide.
    const timer = window.setInterval(() => { if (child.closed) back(); }, 500);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('pagehide', close);
      child.removeEventListener('pagehide', back);
      close();
      back();
    };
  }, [id, onPopped, place]);

  const popOut = () => {
    const slot = freeCorner(windows);
    if (slot === undefined) return;
    const place = openScreenWindow(slot);
    if (place.kind === 'popup' && document.fullscreenElement === figure.current) void document.exitFullscreen().catch(ignore);
    onPopped({ kind: 'open', id, place });
  };
  if (popup) return <ScreenWindow place={popup} name={name} engine={engine} screen={screen}
    interrupted={cut} message={message} onPicture={picture} />;

  return (
    <figure ref={figure} className="watched-screen" aria-label={'Screen of ' + name} tabIndex={-1} data-who={identity}
      hidden={!!popped} data-quiet={hidden || undefined} style={box && placed(box)}
      onPointerDown={event => { finger.current = event.pointerType === 'touch'; }}
      onClick={event => { if (finger.current && !tools.current?.contains(event.target as Node)) tap(); }}
      onDoubleClick={event => { if (!finger.current && !tools.current?.contains(event.target as Node)) toggleFull(); }}>
      {shows && <SharedScreen track={paused || (popped && cut) ? undefined : track} words={message} video={video} label={'Screen from ' + name} onPicture={picture} />}
      {message && <p className="watched-screen__message" role="status">
        {paused ? <Icon name="pause" size={20} /> : <Spinner size={20} />}{message}</p>}
      {place?.kind === 'blocked' && <p className="watched-screen__blocked" role="alert">
        Allow pop-ups for Clarity to open this screen in a window.
      </p>}
      <div ref={tools} className="watched-screen__tools">
        <span className="watched-screen__who">
          <strong><bdi>{name}</bdi></strong>
          {!message && <SharePill screen="live" />}
          {quality.kind === 'limited' && <span className="watched-screen__note">{limits[quality.reason]}</span>}
        </span>
        {full && <span className="watched-screen__mic"><MicButtons engine={engine} snapshot={snapshot} /></span>}
        <span className="watched-screen__buttons">
          {screen.hasAudio && <Popover label={'Volume of ' + name + '’s screen'} side="top" align="end" width={240}
            trigger={props => <IconButton {...props} icon={screen.volume === 0 ? 'speaker-off' : 'speaker'} label="Volume" tooltipSide="top" />}>
            <Slider label="Screen volume" value={screen.volume} format={value => value + '%'} onChange={value => engine.screenVolume(id, value)} />
          </Popover>}
          <Popover label="Picture quality" side="top" align="end" width={280}
            trigger={props => <IconButton {...props} icon="signal" label="Picture quality" tooltipSide="top" />}>
            <Quality engine={engine} screen={screen} />
          </Popover>
          <IconButton icon={full ? 'collapse' : 'expand'} label={full ? 'Leave full screen' : 'Full screen'} tooltipSide="top" onClick={toggleFull} />
          {document.pictureInPictureEnabled && !paused && <IconButton icon="picture-in-picture" label="Picture in picture" tooltipSide="top"
            onClick={() => {
              // The browser has one native PiP slot. Never evict a screen
              // already playing there when another person's picture opens.
              if (document.pictureInPictureElement) popOut();
              else void video.current?.requestPictureInPicture().catch(ignore);
            }} />}
          <IconButton icon="popout" label="Open in a window" tooltipSide="top" onClick={popOut} />
          <IconButton icon="close" label="Stop watching" tooltipSide="top" onClick={() => engine.watch(id, false)} />
        </span>
      </div>
    </figure>
  );
}

function Quality({ engine, screen: { id, quality, paused, stats } }: { engine: VoiceEngine; screen: Screen }) {
  const { width, height, fps, kbps, loss } = (!paused && stats) || {};
  const rows: StatRow[] = [
    ['Picture', width && height ? formatResolution(width, height) : null],
    ['Frame rate', fps === undefined ? null : fps + ' fps'],
    ['Bitrate', kbps === undefined ? null : formatBitrate(1000 * kbps)],
    ['Packet loss', loss === undefined ? null : formatPercent(loss)],
  ];
  return <div className="screen-quality">
    <SaveBandwidth on={quality.kind === 'saving'} onChange={on => engine.screenQuality(id, on ? 'saving' : 'auto')} />
    <StatRows rows={rows} />
  </div>;
}
