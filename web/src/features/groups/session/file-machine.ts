import type { ChannelMessage, FileAction, FileKind, FileResponse, GroupError, Media, MediaKind, ReplyTarget } from '@/generated/protocol';
import { mediaWords } from './media-words';

const MB = 1024 * 1024;
export const fileLimit = 4 * MB;
/** The server wants words with every message, also with one that is a file. */
export const fileBody = 'Shared a file';

/** A name the server accepts. A screenshot or recording can have dots in its
 * time, and Windows keeps a few names for devices. The ending includes its dot. */
export function sharedFileName(base: string, ending: string, fallback: string) {
  let stem = base.normalize('NFC').replace(/[^\p{Alphabetic}\p{N} _()-]+/gu, '-').trim();
  while (new TextEncoder().encode(stem + ending).length > 120) stem = [...stem].slice(0, -1).join('').trimEnd();
  if (/^(?:con|prn|aux|nul|(?:com|lpt)\p{N})$/iu.test(stem)) stem += '_';
  return (stem || fallback) + ending;
}

/** The text of a message that is only a file. Nobody typed it, so it is not shown. */
export function wordsOfFile({ attachment, media }: ChannelMessage) {
  return media?.type === 'available' ? mediaWords(media.kind, media.milliseconds) : attachment && fileBody;
}

/** A preview is the small picture of an image, or the still of a video. */
export type Intent = { kind: 'upload'; nonce: string } | { kind: 'preview' } |
  { kind: 'download'; size: number; format: FileKind | MediaKind; name: string };

/** The most that a pass of the server lets through, and how it calls the small
 * pictures it made. */
const answers = {
  content: { most: fileLimit, preview: 'preview.png', kind: 'png' },
  media: { most: 50 * 1024 * 1024, preview: 'still.jpg', kind: 'video' },
} as const;

/** Each operation owns one socket. Challenge, signing, authentication and
 * authorization occur in order. Only Ready permits an upload. Only Content
 * or Media with the requested format, name and size permits a download. Stored,
 * complete and failed are terminal. Disconnect, timeout and cancellation
 * fail any active phase, and so does silence. A late signature cannot revive a
 * failed transfer. */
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
  } else if (state.kind === 'authorizing' && (reply.type === 'content' || reply.type === 'media')) {
    const { most, preview, kind } = answers[reply.type];
    const matches = intent.kind === 'preview'
      ? reply.kind === kind && reply.name === preview && reply.size <= 1024 * 1024
      : reply.kind === intent.format && reply.size === intent.size && reply.name === intent.name;
    if (matches && reply.size > 0 && reply.size <= most) return { kind: 'receiving', remaining: reply.size };
  }
  return fail;
}

/** A voice message or a video that the server still has. */
export type MediaInfo = Extract<Media, { type: 'available' }>;

/** What the server has to know about a voice message or a video. */
export interface MediaFacts {
  kind: MediaKind;
  milliseconds: number;
  /** The size of the picture. */
  width?: number;
  height?: number;
  /** How loud a voice message is over its length: up to 64 numbers from 0 to 31. */
  waveform?: number[];
  /** A small picture of a video, a JPEG or PNG of at most 256 KB. */
  still?: Blob;
  /** Made here, so it exists nowhere else. */
  recorded?: boolean;
  /** Why the recording ended when nobody ended it. */
  note?: string;
  /** Whether the microphone is in a recording of the screen. */
  microphone?: boolean;
}

/** One file with all that the server gets about it. The nonce keeps a second
 * try from sharing it twice. */
export interface Choice { file: File; nonce: string; media?: MediaFacts; replyTo?: ReplyTarget }

export const isVideo = (name: string) => /\.(?:webm|mp4|m4v|mov)$/iu.test(name);

/** Why a file cannot go into a conversation. A server that takes videos says how
 * large they may be. */
export function fileProblem({ name, size }: File, videos = 0) {
  const most = Math.floor(videos / MB) + ' MB';
  if (videos && isVideo(name)) return size > videos ? `This video is ${Math.ceil(size / MB)} MB. Choose one up to ${most}.` : undefined;
  if (size && size <= fileLimit && /\.(?:jpe?g|png|txt)$/iu.test(name)) return undefined;
  return 'Choose a PNG, JPEG or TXT file up to 4 MB' + (videos ? `, or an MP4, MOV or WebM video up to ${most}.` : '.');
}

/** A selection belongs to the draft of its conversation until Send. The same
 * file and nonce survive failure for explicit retry. Cancel or a matching
 * acknowledgement releases them. Reading finds out what a chosen video is. Only
 * what is known about its own nonce ends that, and a video that says nothing
 * about itself becomes invalid. A new selection retires the previous one, but
 * not one on its way or a recording, which exists only here. So a recording
 * also comes back when someone cancels its upload, on its way or failed, and a
 * second cancel releases it. Recording holds the place for one that is being
 * made, or that someone takes out to look at it again, and only its nonce can
 * fill it or give it back. Send fixes what a voice message or a video answers.
 * When that is gone, the next try answers nothing. Late completions are
 * ignored. */
export type Selection = { kind: 'empty' | 'sent' } | { kind: 'invalid'; error: string } | { kind: 'recording'; nonce: string; of: MediaKind } |
  { kind: 'reading'; file: File; nonce: string } |
  Choice & { kind: 'chosen' | 'sending' } | Choice & { kind: 'retry'; error: string };

/** Whether another file can take its place. */
export const replaceable = (state: Selection) => state.kind !== 'sending' && state.kind !== 'recording' && !('media' in state && state.media?.recorded);

export type PickEvent = { kind: 'cancel' } | { kind: 'record'; nonce: string; of: MediaKind } | { kind: 'release'; nonce: string } |
  { kind: 'select'; file: File; nonce: string; media?: MediaFacts } |
  { kind: 'read'; file: File; nonce: string } |
  { kind: 'known'; nonce: string; video?: { file: File; media: MediaFacts } } |
  /** Says why there will be no file. */
  { kind: 'refuse'; nonce: string; error: string } |
  { kind: 'send'; replyTo?: ReplyTarget } | { kind: 'sent'; nonce: string } |
  { kind: 'error'; nonce: string; error: string; answerGone?: boolean };

export function chooseFile(state: Selection, event: PickEvent): Selection {
  switch (event.kind) {
    case 'cancel': {
      if ((state.kind !== 'sending' && state.kind !== 'retry') || !state.media?.recorded) return { kind: 'empty' };
      const { file, nonce, media } = state;
      return { kind: 'chosen', file, nonce, media };
    }
    case 'record': {
      const { nonce, of } = event;
      const taken = state.kind === 'recording' || ('file' in state && !(state.kind === 'chosen' && state.nonce === nonce));
      return taken ? state : { kind: 'recording', nonce, of };
    }
    case 'release': return state.kind === 'recording' && state.nonce === event.nonce ? { kind: 'empty' } : state;
    case 'select': case 'read': case 'refuse': {
      const { nonce } = event;
      if (state.kind === 'recording' ? state.nonce !== nonce : !replaceable(state)) return state;
      if (event.kind === 'refuse') return { kind: 'invalid', error: event.error };
      if (event.kind === 'read') return { kind: 'reading', file: event.file, nonce };
      const { file, media } = event;
      if (media && file.size) return { kind: 'chosen', file, nonce, media };
      const error = fileProblem(file);
      return error ? { kind: 'invalid', error } : { kind: 'chosen', file, nonce };
    }
    case 'known': {
      const { nonce, video } = event;
      if (state.kind !== 'reading' || state.nonce !== nonce) return state;
      return video ? { kind: 'chosen', nonce, ...video } : { kind: 'invalid', error: 'This video can’t be read. Choose another one.' };
    }
    case 'send': {
      if (state.kind !== 'chosen' && state.kind !== 'retry') return state;
      const { file, nonce, media, replyTo = event.replyTo } = state;
      return { kind: 'sending', file, nonce, ...(media && { media }), ...(media && replyTo && { replyTo }) };
    }
    case 'sent': return state.kind === 'sending' && state.nonce === event.nonce ? { kind: 'sent' } : state;
    case 'error': {
      if (state.kind !== 'sending' || state.nonce !== event.nonce) return state;
      const next: Selection = { ...state, kind: 'retry', error: event.error };
      if (event.answerGone) delete next.replyTo;
      return next;
    }
  }
}

/** What goes up for a file, and what the server has to know first. */
export function uploadOf({ file, nonce, media, replyTo }: Choice): { action: FileAction; parts: Blob[] } {
  const { name, size } = file;
  if (!media) return { action: { type: 'upload', name, size, nonce, body: fileBody }, parts: [file] };
  const { kind, milliseconds, width, height, waveform, still } = media;
  return {
    action: { type: 'uploadMedia', nonce, body: mediaWords(kind, milliseconds), replyTo, kind, name, size, milliseconds, width, height, waveform, poster: still?.size ?? 0 },
    parts: still ? [still, file] : [file],
  };
}

/** A read starts idle, then waits for one identified operation. Only its
 * result can show a decoded picture with its file, complete a download or show
 * an error. Dismissal and unmount retire the ticket and discard the picture. */
export type FileView = { kind: 'idle' } | { kind: 'pending'; ticket: number } |
  { kind: 'picture'; image: ImageBitmap; file: Blob } | { kind: 'error'; error: string };
type ViewEvent = { kind: 'start'; ticket: number } | { kind: 'dismiss' } |
  { kind: 'finish'; ticket: number; result: Exclude<FileView, { kind: 'pending' }> };

export function fileView(state: FileView, event: ViewEvent): FileView {
  if (event.kind === 'dismiss') return { kind: 'idle' };
  if (event.kind === 'start') return { kind: 'pending', ticket: event.ticket };
  return state.kind === 'pending' && state.ticket === event.ticket ? event.result : state;
}
