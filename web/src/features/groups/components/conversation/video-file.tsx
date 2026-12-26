import { useEffect, useReducer, useRef, type CSSProperties } from 'react';
import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { ignoreSecondPress } from '@/components/ui/second-press';
import { seekable } from '@/lib/media/webm';
import type { Conversation } from '../../session/channel-machine';
import type { MediaInfo } from '../../session/file-machine';
import { TransferError } from '../../session/file-transfer';
import { useGroupsSession } from '../../session/groups-context';
import { lengthOf } from '../../session/media-words';
import { fileSize } from './file-size';
import { Moving } from './moving';
import { Picture } from './picture';
import { useTabStop } from './tab-stop';
import { save } from './use-file';
import { usePreview } from './use-preview';
import { videoTransition } from './video-machine';
import { VideoPlayer } from './video-player';

/** A video that came with a message. Its place has the final size from the
 * start, and only the still loads by itself. */
export function VideoFile({ at, messageId, file }: { at: Conversation; messageId: string; file: MediaInfo }) {
  const session = useGroupsSession();
  const box = useRef<HTMLElement>(null);
  /** Where it goes on after another one had its turn, in seconds. */
  const place = useRef(0);
  const [state, tell] = useReducer(videoTransition, { kind: 'still' });
  const still = usePreview(box, at, messageId, file.poster);
  const tabIndex = useTabStop();
  const { groupId, channelId } = at;
  const { name, size, milliseconds, width = 16, height = 9 } = file;

  const ticket = state.kind === 'loading' ? state.ticket : undefined;
  useEffect(() => {
    if (!ticket) return;
    const cancel = new AbortController();
    session.transfer({ groupId, channelId, action: { type: 'fetch', messageId, preview: false } },
      { kind: 'download', format: 'video', name, size }, cancel.signal).then(seekable).then(
      file => tell({ kind: 'loaded', ticket, file }),
      (error: unknown) => tell({ kind: 'failed', ticket, error: (error instanceof TransferError ? error : new TransferError('unavailable')).message }));
    return () => cancel.abort();
  }, [channelId, groupId, messageId, name, session, size, ticket]);
  const holds = state.kind !== 'still' && state.kind !== 'failed';
  useEffect(() => holds ? session.watched.begin(() => tell({ kind: 'leave' })) : undefined, [holds, session]);

  const waits = state.kind === 'still' || state.kind === 'loading';
  const press = () => tell({ kind: 'press', ticket: Symbol(name) });
  const length = lengthOf(milliseconds);
  const words = state.kind === 'failed' ? state.error : state.kind === 'foreign' ? 'Your browser can’t play this video.' : undefined;
  return (
    <figure ref={box} className="video" aria-label={name} tabIndex={-1} style={{ '--width': width, '--height': height } as CSSProperties}>
      {still?.kind === 'shown' && <Picture image={still.image} name="" />}
      {waits && !(file.poster && still?.kind !== 'failed') && <bdi className="video__name" aria-hidden="true">{name}</bdi>}
      {waits && <button type="button" className="video__start" tabIndex={tabIndex}
        aria-label={ticket ? 'Cancel loading ' + name : `Play ${name}, ${length}, ${fileSize(size)}`}
        onClick={event => {
          if (ticket) return tell({ kind: 'leave' });
          // Who presses everything twice would cancel it.
          ignoreSecondPress(event);
          press();
        }}>
        <span className="video__sign" data-busy={!!ticket || undefined}><Icon name={ticket ? 'close' : 'play'} size={24} /></span>
      </button>}
      {words && <div className="video__words">
        <strong><bdi>{name}</bdi></strong>
        <p role={state.kind === 'failed' ? 'alert' : 'status'}>{words}</p>
        {state.kind === 'foreign' ? <Button size="sm" icon="download" tabIndex={tabIndex} aria-label={'Download ' + name} onClick={() => save(state.file, name)}>Download</Button>
          : <Button size="sm" icon="refresh" tabIndex={tabIndex} onClick={press}>Try again</Button>}
      </div>}
      {state.kind === 'open' ? <VideoPlayer wanted file={state.file} name={name} milliseconds={milliseconds} place={place} onForeign={() => tell({ kind: 'foreign' })} />
        : <span className="video__badge" role="status">{ticket ? <Moving id={messageId} word="Loading" /> : length}</span>}
    </figure>
  );
}
