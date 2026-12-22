import { useContext, useLayoutEffect, useReducer, useRef } from 'react';
import type { Attachment } from '@/generated/protocol';
import { chooseFile, fileView, type Intent } from './file-machine';
import { FileContext, transferFile } from './file-transfer';

interface Target { groupId: string; channelId: string }
const button = 'shell-button shell-button--ghost';

function useOperation() {
  const current = useRef<AbortController | null>(null);
  useLayoutEffect(() => () => current.current?.abort(), []);
  function start() {
    current.current?.abort();
    current.current = new AbortController();
    return current.current.signal;
  }
  return { start, cancel: () => current.current?.abort() };
}

export function ShareFile({ target, refresh }: { target: Target; refresh: () => void }) {
  const identity = useContext(FileContext);
  const [selection, dispatch] = useReducer(chooseFile, { kind: 'empty' });
  const operation = useOperation();
  const input = useRef<HTMLInputElement>(null);
  if (!identity) return null;
  async function send() {
    if (!identity || (selection.kind !== 'chosen' && selection.kind !== 'retry')) return;
    const { nonce, file } = selection;
    const signal = operation.start();
    dispatch({ kind: 'send' });
    try {
      await transferFile(identity, { ...target, action: { type: 'upload', name: file.name,
        size: file.size, nonce, body: 'Shared a file' } }, { kind: 'upload', nonce }, signal, file);
      if (signal.aborted) return;
      dispatch({ kind: 'sent', nonce });
      refresh();
    } catch (error) {
      if (!signal.aborted) dispatch({ kind: 'error', nonce, error: error instanceof Error ? error.message : 'Upload failed.' });
    }
  }
  return <div className="groups-row groups-files">
    <input hidden ref={input} type="file" aria-label="Choose attachment" accept=".png,.jpg,.jpeg,.txt"
      onChange={event => {
        const file = event.target.files?.[0];
        event.target.value = '';
        if (file) dispatch({ kind: 'select', file, nonce: crypto.randomUUID() });
      }} />
    <button className={button} type="button" disabled={selection.kind === 'sending'}
      onClick={() => input.current?.click()}>Attach file</button>
    <small>PNG, JPEG or TXT, up to 4 MiB. Shared separately for 7 days.</small>
    {selection.kind === 'invalid' && <span role="alert">Choose a nonempty PNG, JPEG or text file up to 4 MiB.</span>}
    {selection.kind === 'sent' && <span role="status">File shared</span>}
    {'file' in selection && <>
      <bdi>{selection.file.name}</bdi>
      {selection.kind === 'retry' && <span role="alert">{selection.error}</span>}
      <button type="button" className={button} disabled={selection.kind === 'sending'} onClick={() => void send()}>
        {selection.kind === 'sending' ? 'Uploading…' : selection.kind === 'retry' ? 'Retry upload' : 'Send file'}
      </button>
      <button type="button" className={button} onClick={() => {
        operation.cancel();
        dispatch({ kind: 'cancel' });
      }}>Cancel upload</button>
    </>}
  </div>;
}

function Thumbnail({ image, name }: { image: ImageBitmap; name: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    canvas.current?.getContext('2d')?.drawImage(image, 0, 0);
  }, [image]);
  return <canvas role="img" aria-label={'Preview of ' + name} ref={canvas} width={image.width} height={image.height} />;
}

function save(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = /^[\p{L}\p{N} _()-]+\.(?:png|jpe?g|txt)$/iu.test(name) ? name : 'attachment.bin';
  // A click only queues the download. Some browsers open the URL later.
  try { link.click(); } finally { setTimeout(() => URL.revokeObjectURL(url), 60_000); }
}

export function MessageFile({ target, messageId, file }: {
  target: Target; messageId: string; file: Extract<Attachment, { type: 'available' }>;
}) {
  const identity = useContext(FileContext);
  const operation = useOperation();
  const ticket = useRef(0);
  const [view, dispatch] = useReducer(fileView, { kind: 'idle' });
  useLayoutEffect(() => () => { if (view.kind === 'preview') view.image.close(); }, [view]);
  async function read(preview: boolean) {
    if (!identity) return;
    const signal = operation.start();
    const id = ++ticket.current;
    dispatch({ kind: 'start', ticket: id });
    const intent: Intent = preview ? { kind: 'preview' } :
      { kind: 'download', format: file.kind, name: file.name, size: file.size };
    try {
      const blob = await transferFile(identity, { ...target, action: { type: 'fetch', messageId, preview } }, intent, signal);
      if (signal.aborted) return;
      if (preview) {
        const image = await createImageBitmap(blob);
        if (signal.aborted) return image.close();
        dispatch({ kind: 'finish', ticket: id, result: { kind: 'preview', image } });
      } else {
        save(blob, file.name);
        dispatch({ kind: 'finish', ticket: id, result: { kind: 'idle' } });
      }
    } catch (error) {
      if (!signal.aborted) dispatch({ kind: 'finish', ticket: id,
        result: { kind: 'error', error: error instanceof Error ? error.message : 'Transfer failed.' } });
    }
  }
  return <div className="groups-files">
    <div className="groups-row">
      <bdi>{file.name}</bdi>
      <small>{Math.ceil(file.size / 1024)} KiB · Expires {new Date(file.expiresAt * 1000).toLocaleString()}</small>
      {file.kind !== 'text' && view.kind !== 'preview' &&
        <button className={button} type="button" disabled={view.kind === 'pending'} onClick={() => void read(true)}>Preview image</button>}
      <button className={button} type="button" disabled={view.kind === 'pending'} onClick={() => void read(false)}>Download</button>
      {(view.kind === 'preview' || view.kind === 'pending') &&
        <button className={button} type="button" onClick={() => {
          operation.cancel();
          dispatch({ kind: 'dismiss' });
        }}>{view.kind === 'preview' ? 'Hide preview' : 'Cancel transfer'}</button>}
      {view.kind === 'error' && <span role="alert">{view.error}</span>}
    </div>
    {view.kind === 'preview' && <Thumbnail name={file.name} image={view.image} />}
  </div>;
}
