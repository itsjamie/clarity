import { groupsUrl, PROTOCOL_VERSION } from '@/config/environment';
import validate from '@/generated/file-response-validator.js';
import type { FileAction, FileRequest, FileResponse, GroupError, PresenceServerMessage } from '@/generated/protocol';
import { refusals } from './errors';
import { transferStep, type Intent, type Transfer } from './file-machine';
import { hello, type Signer } from './hello';

export interface FileIdentity extends Signer { primary?: string }

/** Why a file could not be moved. An interruption counts as unavailable. */
export class TransferError extends Error {
  constructor(readonly code: GroupError, { type }: Pick<FileAction, 'type'> = { type: 'fetch' }) {
    super((type === 'uploadMedia' ? mediaErrors[code] : undefined) ?? (type === 'fetch' ? undefined : uploadErrors[code]) ??
      errors[code] ?? 'The transfer was interrupted. Try again.');
  }
}

const errors: Partial<Record<GroupError, string>> = {
  invalid: 'This picture can’t be shown here. You can still download it.',
  forbidden: 'Access to this conversation changed.',
  notFound: 'This file is no longer available.',
  limitReached: 'The server is busy. Try again in a moment.',
  rateLimited: 'Too many transfers. Try again in a minute.',
  busy: refusals.busy,
  accountFull: refusals.accountFull,
  serverFull: refusals.serverFull,
};

const uploadErrors: Partial<Record<GroupError, string>> = {
  invalid: 'Check the file contents and name. Use one extension and a short, simple name.',
  conflict: 'The original upload changed or expired. Check the conversation.',
  limitReached: 'Storage or transfer limit reached. Try later or delete an old file.',
  unavailable: 'The upload was interrupted. Trying again won’t share it twice.',
};

/** What is different for a voice message or a video. */
const mediaErrors: Partial<Record<GroupError, string>> = {
  invalid: 'The server doesn’t take this file.',
  notFound: 'The message you’re answering changed or is gone. Try again to send this without it.',
};

/** What the server wants at once, and how much of a file is read for that. */
const PIECE = 4096;
const PORTION = 64 * PIECE;
/** How long nothing may move. The server gives up sooner, but a connection can
 * also end without a word. */
const SILENCE = 25_000;

/** What a canvas or a player takes it for. A file to save has no say in it. */
function typeOf({ type, kind, name }: Extract<FileResponse, { type: 'content' | 'media' }>, intent: Intent) {
  if (intent.kind === 'preview') return type === 'media' ? 'image/jpeg' : 'image/png';
  if (type === 'content') return 'application/octet-stream';
  return kind === 'voice' ? 'audio/webm' : /\.webm$/iu.test(name) ? 'video/webm' : 'video/mp4';
}

/** Looks five times a second, until the returned function ends it. In a tab that
 * was hidden for a minute, Chrome lets a timer that follows another one wait for
 * up to a minute. With a message between the two it is about a second. */
function keepLooking(look: () => void) {
  const { port1, port2 } = new MessageChannel();
  const next = () => window.setTimeout(() => {
    look();
    port2.postMessage(0);
  }, 200);
  let timer = next();
  port1.onmessage = () => { timer = next(); };
  return () => {
    clearTimeout(timer);
    port1.close();
  };
}

/** Moves one file over a socket of its own. What goes up are `parts`, each cut
 * from its own start. A cancel before the end leaves nothing with the server.
 * `progress` hears how much has moved, from 0 to 1. */
export function transferFile(identity: FileIdentity, request: FileRequest, intent: Intent,
  signal: AbortSignal, parts: Blob[] = [], progress: (share: number) => void = () => undefined): Promise<Blob> {
  const size = intent.kind === 'download' ? intent.size : parts.reduce((sum, part) => sum + part.size, 0);
  return new Promise((resolve, reject) => {
    if (signal.aborted) return reject(new Error('Canceled'));
    const url = groupsUrl();
    const socket = new WebSocket(url + '?transfer=1');
    socket.binaryType = 'arraybuffer';
    let state: Transfer = { kind: 'challenge' };
    const chunks: ArrayBuffer[] = [];
    let type = 'application/octet-stream';
    // What the browser got to send, how much of it had left at the last look,
    // and the piece that waits for that.
    let handed = 0;
    let gone = 0;
    let last: Uint8Array<ArrayBuffer> | undefined;
    let moved = performance.now();
    const lookAway = keepLooking(look);
    // The server ends every transfer after 180 seconds and one more for every
    // 25,000 bytes.
    const timer = window.setTimeout(stop, 190_000 + size / 25);
    signal.addEventListener('abort', stop, { once: true });
    socket.onerror = socket.onclose = stop;

    function stop() { advance({ kind: 'stop' }); }
    function advance(event: Parameters<typeof transferStep>[2]) {
      const next = transferStep(state, intent, event);
      if (next === state) return;
      state = next;
      if (next.kind === 'failed' || next.kind === 'stored' || next.kind === 'complete') {
        clearTimeout(timer);
        lookAway();
        signal.removeEventListener('abort', stop);
        socket.onclose = socket.onerror = socket.onmessage = null;
        socket.close();
        if (next.kind === 'failed') reject(new TransferError(next.error, request.action));
        else resolve(new Blob(chunks, { type }));
      }
      return next.kind;
    }

    /** Hands the file to the browser, which sends it as fast as it can, also in
     * a tab that nobody looks at. A socket that closes still sends what it got,
     * and the last piece shares the file. So that one waits. A blob for each
     * piece would be shorter, and stops Safari for seconds. */
    async function send() {
      for (const part of parts) {
        for (let at = 0; at < part.size; at += PORTION) {
          const bytes = new Uint8Array(await part.slice(at, at + PORTION).arrayBuffer());
          if (state.kind !== 'sending') return;
          for (let i = 0; i < bytes.length; i += PIECE) {
            const piece = bytes.subarray(i, i + PIECE);
            if (handed + piece.length === size) last = piece;
            else hand(piece);
          }
        }
      }
    }
    function hand(piece: Uint8Array<ArrayBuffer>) {
      socket.send(piece);
      handed += piece.length;
    }

    /** Sees what a socket does not tell: how much has left, and that nothing
     * moves anymore. */
    function look() {
      const now = performance.now();
      if (state.kind === 'sending') {
        const waiting = socket.bufferedAmount;
        // Behind the last byte only an answer is still to come.
        if (!waiting || handed - waiting > gone) moved = now;
        gone = handed - waiting;
        if (last && !waiting) {
          hand(last);
          last = undefined;
        }
        progress(gone / size);
      }
      if (now - moved > SILENCE) stop();
    }

    async function receive(data: unknown) {
      moved = performance.now();
      if (data instanceof ArrayBuffer) {
        chunks.push(data);
        advance({ kind: 'chunk', size: data.byteLength });
        if (state.kind === 'receiving') progress(1 - state.remaining / size);
        return;
      }
      if (typeof data !== 'string' || data.length > 4096) return stop();
      const frame: unknown = JSON.parse(data);
      if (state.kind === 'challenge' || state.kind === 'authenticating') {
        const auth = frame as PresenceServerMessage;
        if (auth.protocolVersion !== PROTOCOL_VERSION) return stop();
        if (auth.type === 'presence:challenge' && typeof auth.nonce === 'string' &&
            advance({ kind: 'challenge' }) === 'signing') {
          const answer = await hello(identity, url, auth.nonce);
          if (advance({ kind: 'signed' }) !== 'authenticating') return;
          socket.send(answer);
        } else if (auth.type === 'presence:ready' && auth.code === identity.code &&
            advance({ kind: 'authenticated' }) === 'authorizing') {
          socket.send(JSON.stringify({ ...request, actingFor: identity.primary }));
        } else stop();
        return;
      }
      if (!validate(frame)) return stop();
      const reply = frame as FileResponse;
      if (reply.type === 'content' || reply.type === 'media') type = typeOf(reply, intent);
      if (advance({ kind: 'response', reply }) !== 'sending') return;
      if (!size) return stop();
      await send();
    }
    socket.onmessage = event => { void receive(event.data).catch(stop); };
  });
}
