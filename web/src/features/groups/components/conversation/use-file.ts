import { useCallback, useEffect, useLayoutEffect, useReducer, useRef } from 'react';
import type { Attachment, FileKind, MediaKind } from '@/generated/protocol';
import type { Conversation } from '../../session/channel-machine';
import { fileView, type MediaInfo } from '../../session/file-machine';
import { TransferError } from '../../session/file-transfer';
import { useGroupsSession } from '../../session/groups-context';
import { drawable } from './picture-size';

export type FileInfo = Extract<Attachment, { type: 'available' }>;

/** The original of a file that came with a message. It moves only when someone
 * asks for it, to look at it or to save it. */
export function useFile(at: Conversation, messageId: string, { kind, name, size }: FileInfo | MediaInfo) {
  const session = useGroupsSession();
  const operation = useRef<AbortController>(undefined);
  const ticket = useRef(0);
  const [view, dispatch] = useReducer(fileView, { kind: 'idle' });
  useEffect(() => () => operation.current?.abort(), []);
  // Releases the decoded picture once it is no longer shown.
  useLayoutEffect(() => () => { if (view.kind === 'picture') view.image.close(); }, [view]);

  const read = useCallback(async (look: boolean) => {
    operation.current?.abort();
    const { signal } = operation.current = new AbortController();
    const id = ++ticket.current;
    dispatch({ kind: 'start', ticket: id });
    try {
      const file = await session.transfer({ groupId: at.groupId, channelId: at.channelId, action: { type: 'fetch', messageId, preview: false } },
        { kind: 'download', format: kind, name, size }, signal);
      if (signal.aborted) return;
      if (look) {
        const image = await decoded(file, kind);
        if (signal.aborted) return image.close();
        dispatch({ kind: 'finish', ticket: id, result: { kind: 'picture', image, file } });
      } else {
        save(file, name);
        dispatch({ kind: 'finish', ticket: id, result: { kind: 'idle' } });
      }
    } catch (error) {
      if (!signal.aborted) dispatch({ kind: 'finish', ticket: id,
        result: { kind: 'error', error: (error instanceof TransferError ? error : new TransferError('unavailable')).message } });
    }
  }, [at, kind, messageId, name, session, size]);

  return {
    view,
    look: useCallback(() => void read(true), [read]),
    download: useCallback(() => void read(false), [read]),
    stop: useCallback(() => {
      operation.current?.abort();
      dispatch({ kind: 'dismiss' });
    }, []),
  };
}

/** A picture that is what it says. One that the browser cannot draw fails too. */
async function decoded(file: Blob, kind: FileKind | MediaKind) {
  try {
    if (await drawable(file, kind)) return await createImageBitmap(file);
  } catch { /* It is damaged. */ }
  throw new TransferError('invalid');
}

export function save(file: Blob, name: string) {
  const url = URL.createObjectURL(file);
  const link = document.createElement('a');
  link.href = url;
  link.download = /^[\p{L}\p{N} _()-]+\.(?:png|jpe?g|txt|webm|mp4|m4v|mov)$/iu.test(name) ? name : 'attachment.bin';
  // A click only queues the download. Some browsers open the URL later.
  try { link.click(); } finally { setTimeout(() => URL.revokeObjectURL(url), 60_000); }
}
