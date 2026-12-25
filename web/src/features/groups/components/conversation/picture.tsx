import { useLayoutEffect, useRef } from 'react';

/** A decoded picture. The page may not show pictures from anywhere else than
 * its own files, so this one is drawn. */
export function Picture({ image, name }: { image: ImageBitmap; name: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => { canvas.current?.getContext('2d')?.drawImage(image, 0, 0); }, [image]);
  return <canvas role="img" aria-label={name} ref={canvas} width={image.width} height={image.height} />;
}
