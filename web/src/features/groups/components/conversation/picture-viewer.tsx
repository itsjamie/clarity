import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type MouseEvent } from 'react';
import { Banner } from '@/components/ui/banner';
import { Button, IconButton } from '@/components/ui/button';
import { Dialog } from '@/components/ui/dialog';
import { Spinner } from '@/components/ui/spinner';
import type { Conversation } from '../../session/channel-machine';
import { fileFacts } from './file-size';
import { Picture } from './picture';
import { save, useFile, type FileInfo } from './use-file';

interface PictureViewerProps {
  at: Conversation;
  messageId: string;
  file: FileInfo;
  /** Stands in until the original is here. */
  small?: ImageBitmap;
  onClose: () => void;
}

/** The server makes no small picture larger than this, and leaves the ones
 * alone that are smaller. */
const SMALL = 384;

/** A picture in the whole window. The original is fetched for it, so it is as
 * sharp as it was shared. */
export function PictureViewer({ at, messageId, file, small, onClose }: PictureViewerProps) {
  const { view, look, download } = useFile(at, messageId, file);
  const stage = useRef<HTMLDivElement>(null);
  const note = useRef<HTMLDivElement>(null);
  /** The point of the picture to keep in the middle, while it has its own size
   * and goes on outside of the window. */
  const [actual, setActual] = useState<{ x: number; y: number }>();
  /** Whether the window is too small for it. */
  const [cut, setCut] = useState(false);
  useEffect(look, [look]);

  const original = view.kind === 'picture' ? view.image : undefined;
  const image = original ?? small;
  useLayoutEffect(() => {
    const node = stage.current;
    if (!node || !original) return;
    const measure = () => {
      const style = getComputedStyle(node);
      setCut(original.width > node.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)
        || original.height > node.clientHeight - parseFloat(style.paddingBottom));
    };
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    measure();
    return () => observer.disconnect();
  }, [original]);
  useLayoutEffect(() => {
    const node = stage.current;
    if (!node || !actual) return;
    node.scrollLeft = actual.x * node.scrollWidth - node.clientWidth / 2;
    node.scrollTop = actual.y * node.scrollHeight - node.clientHeight / 2;
  }, [actual]);

  const zoom = (event: MouseEvent<HTMLElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    if (actual) setActual(undefined);
    else if (cut) setActual({ x: (event.clientX - box.left) / box.width, y: (event.clientY - box.top) / box.height });
  };
  const whole = original || !small || Math.max(small.width, small.height) < SMALL;
  return (
    <Dialog full title={file.name} subtitle={fileFacts(file)} onClose={onClose} actions={<>
      {(cut || actual) && <IconButton icon="fit" label="Actual size" pressed={!!actual} onClick={() => setActual(actual ? undefined : { x: 0.5, y: 0.5 })} />}
      <IconButton icon="download" label={'Download ' + file.name} busy={view.kind === 'pending'}
        onClick={() => { if (view.kind === 'picture') save(view.file, file.name); else download(); }} />
    </>}>
      <div ref={stage} className="picture-stage" data-cut={cut || undefined} data-actual={!!actual || undefined}
        onClick={event => { if (event.target === event.currentTarget) onClose(); }}>
        {image && <div className="picture-stage__picture" onClick={zoom}
          style={{ '--natural': whole ? image.width + 'px' : '100cqw', '--ratio': image.width / image.height } as CSSProperties}>
          <Picture image={image} name={file.name} />
        </div>}
      </div>
      {(view.kind === 'pending' || view.kind === 'error') && <div ref={note} tabIndex={-1} className="picture-stage__note">
        {view.kind === 'pending' ? <p role="status"><Spinner /> Loading…</p>
          : <Banner tone="error" action={<Button size="sm" onClick={() => {
            // The button goes away. What comes in its place keeps the focus.
            note.current?.focus();
            look();
          }}>Try again</Button>}>{view.error}</Banner>}
      </div>}
    </Dialog>
  );
}
