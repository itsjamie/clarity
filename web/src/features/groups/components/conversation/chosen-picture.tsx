import { useEffect, useState } from 'react';
import { Icon, type IconName } from '@/components/ui/icon';
import { isVideo, type Selection } from '../../session/file-machine';
import { Picture } from './picture';
import { drawable } from './picture-size';

/** The file that a draft has. */
export type HeldFile = Extract<Selection, { file: File }>;

/** What someone is about to share, small. The browser draws it from the file,
 * and nothing leaves this device. */
export function ChosenPicture({ file: held }: { file: HeldFile }) {
  const { file } = held;
  const { name } = file;
  const media = held.kind === 'reading' ? undefined : held.media;
  const source = media?.still ?? (/\.(?:png|jpe?g)$/iu.test(name) ? file : undefined);
  const [image, show] = useState<ImageBitmap>();
  useEffect(() => {
    if (!source) return;
    let gone = false;
    let drawn: ImageBitmap | undefined;
    const kind = /\.png$/iu.test(name) ? 'png' : 'jpeg';
    void drawable(source, kind).then(fits => fits ? createImageBitmap(source, { resizeHeight: 80, resizeQuality: 'medium' }) : undefined).then(result => {
      drawn = result;
      if (gone) drawn?.close();
      else show(drawn);
    }, () => undefined);
    return () => {
      gone = true;
      drawn?.close();
      show(undefined);
    };
  }, [name, source]);
  const icon: IconName = media?.kind === 'voice' ? 'mic' : isVideo(name) ? 'video' : /\.txt$/iu.test(name) ? 'file' : 'image';
  return image ? <span className="composer__picture"><Picture image={image} name={name} /></span> : <Icon name={icon} size={16} />;
}
