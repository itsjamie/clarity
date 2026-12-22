import type { FileKind, FileResponse, GroupError } from '@/generated/protocol';

export const fileLimit = 4 * 1024 * 1024;
export type Intent = { kind: 'upload'; nonce: string } | { kind: 'preview' } |
  { kind: 'download'; size: number; format: FileKind; name: string };

/** Each operation owns one socket. Challenge, signing, authentication and
 * authorization occur in order. Only Ready permits an upload. Only Content
 * with the requested format, name and size permits a download. Stored,
 * complete and failed are terminal. Disconnect, timeout and cancellation
 * fail any active phase. A late signature cannot revive a failed transfer. */
export type Transfer =
  | { kind: 'challenge' | 'signing' | 'authenticating' | 'authorizing' | 'sending' }
  | { kind: 'receiving'; remaining: number }
  | { kind: 'stored' | 'complete' }
  | { kind: 'failed'; error: GroupError };

type Event = { kind: 'challenge' | 'signed' | 'authenticated' | 'stop' } |
  { kind: 'response'; reply: FileResponse } | { kind: 'chunk'; size: number };

export function transferStep(state: Transfer, intent: Intent, event: Event): Transfer {
  if (state.kind === 'stored' || state.kind === 'complete' || state.kind === 'failed') return state;
  const fail: Transfer = { kind: 'failed', error: 'unavailable' };
  if (state.kind === 'challenge' && event.kind === 'challenge') return { kind: 'signing' };
  if (state.kind === 'signing' && event.kind === 'signed') return { kind: 'authenticating' };
  if (state.kind === 'authenticating' && event.kind === 'authenticated') return { kind: 'authorizing' };
  if (state.kind === 'receiving' && event.kind === 'chunk' && event.size === Math.min(state.remaining, 4096)) {
    return event.size === state.remaining ? { kind: 'complete' } :
      { kind: 'receiving', remaining: state.remaining - event.size };
  }
  if (event.kind !== 'response') return fail;
  const { reply } = event;
  if (reply.type === 'error') return { kind: 'failed', error: reply.error };
  if (intent.kind === 'upload') {
    if (state.kind === 'authorizing' && reply.type === 'ready') return { kind: 'sending' };
    if (state.kind === 'sending' && reply.type === 'stored' && reply.nonce === intent.nonce) return { kind: 'stored' };
  } else if (state.kind === 'authorizing' && reply.type === 'content' && reply.size > 0 && reply.size <= fileLimit) {
    const matches = intent.kind === 'preview'
      ? reply.kind === 'png' && reply.name === 'preview.png' && reply.size <= 1024 * 1024
      : reply.kind === intent.format && reply.size === intent.size && reply.name === intent.name;
    if (matches) return { kind: 'receiving', remaining: reply.size };
  }
  return fail;
}

/** Selection is local until Send. The same file and nonce survive failure
 * for explicit retry. Cancel or a matching acknowledgement releases them.
 * A new selection retires the previous one. Late completions are ignored. */
export type Selection = { kind: 'empty' | 'invalid' | 'sent' } |
  { kind: 'chosen' | 'sending'; file: File; nonce: string } |
  { kind: 'retry'; file: File; nonce: string; error: string };
type PickEvent = { kind: 'cancel' | 'send' } | { kind: 'select'; file: File; nonce: string } |
  { kind: 'sent'; nonce: string } | { kind: 'error'; nonce: string; error: string };

export function chooseFile(state: Selection, event: PickEvent): Selection {
  if (event.kind === 'cancel') return { kind: 'empty' };
  if (event.kind === 'select') {
    if (state.kind === 'sending') return state;
    if (!event.file.size || event.file.size > fileLimit || !/\.(?:jpe?g|png|txt)$/iu.test(event.file.name)) return { kind: 'invalid' };
    return { kind: 'chosen', file: event.file, nonce: event.nonce };
  }
  if (event.kind === 'send' && (state.kind === 'chosen' || state.kind === 'retry')) {
    return { kind: 'sending', file: state.file, nonce: state.nonce };
  }
  if (state.kind === 'sending' && 'nonce' in event && event.nonce === state.nonce) {
    return event.kind === 'sent' ? { kind: 'sent' } : { ...state, kind: 'retry', error: event.error };
  }
  return state;
}

/** A read starts idle, then waits for one identified operation. Only its
 * result can display a decoded preview, complete a download or show an
 * error. Dismissal and unmount retire the ticket and discard the preview. */
export type FileView = { kind: 'idle' } | { kind: 'pending'; ticket: number } |
  { kind: 'preview'; image: ImageBitmap } | { kind: 'error'; error: string };
type ViewEvent = { kind: 'start'; ticket: number } | { kind: 'dismiss' } |
  { kind: 'finish'; ticket: number; result: Exclude<FileView, { kind: 'pending' }> };

export function fileView(state: FileView, event: ViewEvent): FileView {
  if (event.kind === 'dismiss') return { kind: 'idle' };
  if (event.kind === 'start') return { kind: 'pending', ticket: event.ticket };
  return state.kind === 'pending' && state.ticket === event.ticket ? event.result : state;
}
