import { useCallback, useRef, type ComponentProps } from 'react';
import { gifAddress } from './gif-api';
import type { GifEvent, GifState } from './gif-machine';

/** The picture of a GIF. Its place has a size of its own, so nothing moves when
 * it comes. */
export function GifPicture({ name, state, tell }: { name: string; state: GifState; tell: (event: GifEvent) => void }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  if (state.kind === 'resting' || state.kind === 'failed') return null;
  const { kind, source } = state;
  const moves = kind === 'arriving' || kind === 'moving';
  return <>
    <canvas ref={canvas} className="gif-image" data-shown={!moves || undefined} />
    {kind !== 'standing' && <Image key={source.of + source.pass} address={gifAddress(name, source)} data-shown={moves || undefined}
      onLoad={event => {
        draw(event.currentTarget, canvas.current!);
        tell({ kind: 'loaded', source });
      }} onError={() => tell({ kind: 'failed', source })} />}
  </>;
}

/** An image that loads only while it is in the page. A browser would go on, and
 * what someone sees now would wait for all that they scrolled past. */
function Image({ address, ...props }: { address: string } & ComponentProps<'img'>) {
  const load = useCallback((image: HTMLImageElement) => {
    image.src = address;
    return () => image.removeAttribute('src');
  }, [address]);
  return <img ref={load} alt="" draggable={false} className="gif-image" {...props} />;
}

/** Every browser draws the first picture of an image that moves. Nobody needs
 * more of it than the largest place shows. */
function draw(image: HTMLImageElement, canvas: HTMLCanvasElement) {
  const { naturalWidth: width, naturalHeight: height } = image;
  const scale = Math.min(1, window.devicePixelRatio * Math.min(400 / width, 300 / height));
  canvas.width = Math.max(1, Math.round(width * scale));
  canvas.height = Math.max(1, Math.round(height * scale));
  canvas.getContext('2d')?.drawImage(image, 0, 0, canvas.width, canvas.height);
}
