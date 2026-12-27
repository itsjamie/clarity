import { useEffect, useRef } from 'react';
import { createPortal } from 'react-dom';
import { Icon } from '@/components/ui/icon';
import type { VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';
import { SharedScreen } from './shared-screen';
import type { ScreenPlace } from './screen-window-machine';

/** A separate video sink for the currently selected track. Audio and the
 * subscription belong to the call and are never opened a second time. */
export function ScreenWindow({ place, name, engine, screen, message, interrupted, onPicture }: {
  place: Extract<ScreenPlace, { kind: 'popup' }>;
  name: string; engine: VoiceEngine; screen: VoiceSnapshot['screens'][number];
  message: string | undefined; interrupted: boolean;
  onPicture: (track: MediaStreamTrack, ratio: number) => void;
}) {
  const video = useRef<HTMLVideoElement>(null);
  const { id, track, paused } = screen;
  const doc = place.body.ownerDocument;
  useEffect(() => { doc.title = name + '’s screen · Clarity Share'; }, [doc, name]);
  const full = () => {
    const change = doc.fullscreenElement ? doc.exitFullscreen() : doc.documentElement.requestFullscreen();
    void change.catch(() => undefined);
  };
  return createPortal(
    <main className="screen-window">
      <div className="screen-window__picture" onDoubleClick={doc.fullscreenEnabled ? full : undefined}>
        {track && !paused && !interrupted &&
          <SharedScreen track={track} label={'Screen from ' + name} video={video} onPicture={onPicture} />}
        {message && <p role="status">{message}</p>}
      </div>
      <div className="screen-window__controls">
        <strong><bdi>{name}</bdi></strong>
        {screen.hasAudio && <input type="range" min="0" max="100" value={screen.volume} aria-label="Screen volume"
          onChange={event => engine.screenVolume(id, Number(event.currentTarget.value))} />}
        {doc.fullscreenEnabled && <button type="button" title="Toggle full screen" aria-label="Toggle full screen" onClick={full}>
          <Icon name="expand" size={18} /></button>}
        <button type="button" title="Bring back to the call" aria-label="Bring back to the call" onClick={() => place.host.close()}>
          <Icon name="arrow-left" size={18} /></button>
        <button type="button" title="Stop watching" aria-label="Stop watching" onClick={() => engine.watch(id, false)}>
          <Icon name="close" size={18} /></button>
      </div>
    </main>, place.body,
  );
}
