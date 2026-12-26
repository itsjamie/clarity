import { useCallback, useRef, useState, type ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { Spinner } from '@/components/ui/spinner';
import type { VoiceEngine } from '@/features/voice/voice-engine';
import type { Size } from '@/hooks/use-size';
import { useCallMedia, useChooseShare } from '../../session/groups-context';
import { mirrorWords, runningShare, shapeOf, shareWords, type RunningShare } from './own-share-words';
import { SharePill } from './person-state';
import { SharedScreen } from './shared-screen';
import { fit, type OwnCard } from './stage-layout';
import { useMirror } from './use-mirror';

/** What you share, as the others see it, and what you can do with it. */
export function OwnShare({ engine, sharing, form, picture }: { engine: VoiceEngine; sharing: RunningShare } & Pick<OwnCard, 'form' | 'picture'>) {
  const chooseShare = useChooseShare();
  const { title, text } = shareWords(sharing);
  const settled = sharing.kind !== 'starting';
  const changing = settled && sharing.change.kind !== 'none' && sharing.change.kind !== 'refused';
  const size = form === 'lying' ? 'md' : 'sm';
  return (
    <div className="own-share" data-form={form}>
      <OwnPicture key={sharing.source.track.id} sharing={sharing} room={picture}>
        <p className="own-share__none"><Icon name="monitor" size={20} />{mirrorWords(sharing.source)}</p>
      </OwnPicture>
      <div className="own-share__words">
        {settled && sharing.change.kind !== 'taking' ? <SharePill screen={sharing.kind} /> : <Spinner />}
        <strong>{title}</strong>
        <p>{text}</p>
      </div>
      <div className="own-share__actions">
        {settled && <>
          <Button size={size} variant={sharing.kind === 'live' ? 'neutral' : 'primary'} onClick={() => engine.pauseShare(sharing.kind === 'live')}>
            {sharing.kind === 'live' ? 'Pause' : 'Resume'}</Button>
          <Button size={size} busy={changing} onClick={chooseShare}>Change source</Button>
        </>}
        <Button size={size} variant="danger" onClick={() => engine.stopShare()}>Stop sharing</Button>
      </div>
    </div>
  );
}

/** The same on your own card, for when a screen that you watch has the stage. */
export function OwnShareCard() {
  const media = useCallMedia();
  const sharing = media && runningShare(media.snapshot.sharing);
  return media && sharing ? <OwnShare engine={media.engine} sharing={sharing} form="standing" picture={{ width: 264, height: 264 * 9 / 16 }} /> : null;
}

/** What you share, as large as fits. The children stand in for it when the
 * picture would show this page. */
export function OwnPicture({ sharing: { kind, source }, room, children }: { sharing: RunningShare; room: Size; children: ReactNode }) {
  const video = useRef<HTMLVideoElement>(null);
  const cover = useRef<HTMLSpanElement>(null);
  const [ratio, setRatio] = useState(() => shapeOf(source.track));
  const mirror = useMirror(source, video, cover);
  const onPicture = useCallback((_: MediaStreamTrack, shape: number) => setRatio(shape), []);
  if (mirror === 'mirror') return children;
  return (
    <span className="own-picture" style={fit(Math.min(4, Math.max(0.4, ratio)), room)}>
      <SharedScreen track={source.track} video={video} label="What you share" onPicture={onPicture} />
      {mirror === 'looking' && <span ref={cover} className="own-picture__cover" />}
      {kind === 'paused' && <span className="own-picture__paused"><Icon name="pause" size={20} /></span>}
    </span>
  );
}
