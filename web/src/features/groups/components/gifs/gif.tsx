import { useRef, useState, type CSSProperties } from 'react';
import { Button } from '@/components/ui/button';
import { Spinner } from '@/components/ui/spinner';
import { useInFront } from '@/hooks/use-in-front';
import { savesData } from '@/hooks/use-media';
import { useOnScreen } from '@/hooks/use-on-screen';
import { useTabStop } from '../conversation/tab-stop';
import { gifLabel, type GifLink } from './gif-link';
import { wantOf } from './gif-machine';
import { GifPicture } from './gif-picture';
import { useCalm } from './use-calm';
import { useGif } from './use-gif';

/** For a link that does not say. */
const usual = { width: 320, height: 240 };

/** A GIF in a conversation. It plays while someone can see it, and a press stops
 * it or starts it again. */
export function Gif({ gif, pass }: { gif: GifLink; pass: string }) {
  const place = useRef<HTMLDivElement>(null);
  const sight = useOnScreen(place, '.history__scroll');
  const front = useInFront();
  const saving = savesData();
  const calm = useCalm();
  const [pressed, press] = useState<'playing' | 'stopped'>();
  const now = pressed ?? (calm ? 'stopped' : 'playing');
  const plays = now === 'playing';
  const [state, tell] = useGif(gif.name, { want: wantOf({ sight, front, plays }), pass, stands: calm ? 'still' : 'gif', saving });
  const tabIndex = useTabStop();
  const label = gifLabel(gif.title);
  const { width, height } = gif.size ?? usual;
  return <div ref={place} className="gif" style={{ '--width': width, '--height': height } as CSSProperties}>
    {state.kind === 'failed'
      ? <div className="gif__gone" role="group" aria-label={label}>
        <p>This GIF is gone or can’t be loaded</p>
        <Button size="sm" icon="refresh" tabIndex={tabIndex} onClick={() => tell({ kind: 'again' })}>Try again</Button>
      </div>
      : <button type="button" className="gif__picture" tabIndex={tabIndex} aria-label={label + ', ' + now} onClick={() => press(plays ? 'stopped' : 'playing')}>
        <GifPicture name={gif.name} state={state} tell={tell} />
        {!plays ? <span className="gif__badge">GIF</span> : (state.kind === 'loading' || state.kind === 'arriving') && <span className="gif__badge gif__badge--late"><Spinner size={14} /></span>}
      </button>}
  </div>;
}
