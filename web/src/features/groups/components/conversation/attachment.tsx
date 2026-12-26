import { useRef, useState, type CSSProperties } from 'react';
import { Button, IconButton } from '@/components/ui/button';
import { Icon, type IconName } from '@/components/ui/icon';
import type { Attachment as AnyFile, FileKind, Media, MediaKind } from '@/generated/protocol';
import type { Conversation } from '../../session/channel-machine';
import type { MediaInfo } from '../../session/file-machine';
import { TransferError } from '../../session/file-transfer';
import { useGroupsSession } from '../../session/groups-context';
import { fileFacts } from './file-size';
import { Moving } from './moving';
import { Picture } from './picture';
import { PictureViewer } from './picture-viewer';
import { useTabStop } from './tab-stop';
import { useFile, type FileInfo } from './use-file';
import { usePreview } from './use-preview';
import { VideoFile } from './video-file';
import { VoiceMessage } from './voice-message';

interface FileProps<File> { at: Conversation; messageId: string; file: File }

/** A file that came with a message. Only the small picture of an image loads by
 * itself. */
export function Attachment({ at, messageId, file }: FileProps<AnyFile | Media>) {
  if (file.type === 'expired') return <p className="attachment attachment--gone"><Icon name="file" size={18} /> The file has expired.</p>;
  switch (file.kind) {
    case 'png': case 'jpeg': return <PictureFile at={at} messageId={messageId} file={file} />;
    case 'video': return <VideoFile at={at} messageId={messageId} file={file} />;
    case 'voice': return <VoiceMessage at={at} messageId={messageId} file={file} />;
    default: return <FileRow at={at} messageId={messageId} file={file} />;
  }
}

const icons: Record<FileKind | MediaKind, IconName> = { png: 'image', jpeg: 'image', text: 'file', voice: 'mic', video: 'video' };

function PictureFile({ at, messageId, file }: FileProps<FileInfo>) {
  const { pictures } = useGroupsSession();
  const place = useRef<HTMLDivElement>(null);
  const picture = usePreview(place, at, messageId);
  const tabIndex = useTabStop();
  const [open, setOpen] = useState(false);

  const image = picture?.kind === 'shown' ? picture.image : undefined;
  const size = image ?? pictures.sizeOf(messageId);
  // Without a picture on its way there is only the file.
  const row = picture ? picture.kind === 'failed' : !pictures.automatic;
  return <div ref={place}>
    {row ? <FileRow at={at} messageId={messageId} file={file} onShow={() => pictures.ask(at, messageId)}
      problem={picture?.kind === 'failed' && picture.asked ? new TransferError(picture.error).message : undefined} />
      : <button type="button" tabIndex={tabIndex} className="picture" aria-label={'Open ' + file.name} aria-haspopup="dialog" onClick={() => setOpen(true)}
        style={size && { '--width': size.width, '--height': size.height } as CSSProperties}>
        {image ? <Picture image={image} name={file.name} /> : <Icon name="image" size={24} />}
      </button>}
    {open && <PictureViewer at={at} messageId={messageId} file={file} small={image} onClose={() => setOpen(false)} />}
  </div>;
}

/** The name of a file and what to do with it. */
function FileRow({ at, messageId, file, onShow, problem }: FileProps<FileInfo | MediaInfo> & { onShow?: () => void; problem?: string }) {
  const { view, download, stop } = useFile(at, messageId, file);
  const tabIndex = useTabStop();
  const failure = view.kind === 'error' ? view.error : problem;
  return <div className="attachment">
    <div className="attachment__row">
      <Icon name={icons[file.kind]} size={18} />
      <span className="attachment__text"><bdi>{file.name}</bdi> <span className="quiet">{fileFacts(file)}</span></span>
      {onShow && view.kind !== 'pending' && <Button size="sm" tabIndex={tabIndex} onClick={onShow}>Show image</Button>}
      {view.kind === 'pending' ? <Button size="sm" tabIndex={tabIndex} onClick={stop}>Cancel</Button>
        : <IconButton icon="download" label={'Download ' + file.name} size="sm" tabIndex={tabIndex} onClick={download} />}
    </div>
    {view.kind === 'pending' && <p className="quiet" role="status"><Moving id={messageId} word="Loading" /></p>}
    {failure && <p className="attachment__error" role="alert">{failure}</p>}
  </div>;
}
