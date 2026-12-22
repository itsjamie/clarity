import { createContext } from 'react';
import { groupsUrl, PROTOCOL_VERSION } from '@/config/environment';
import validate from '@/generated/file-response-validator.js';
import type { FileRequest, FileResponse, GroupError, PresenceClientMessage, PresenceServerMessage } from '@/generated/protocol';
import { identityChallengePayload } from '@/lib/identity/identity-challenge';
import { bytesToBase64 } from '@/lib/identity/identity-store';
import { transferStep, type Intent, type Transfer } from './file-machine';

export interface FileIdentity {
  publicKey: string;
  code: string;
  primary?: string;
  sign: (payload: Uint8Array) => Promise<Uint8Array>;
}

/** Uploaded reports a stored file so an open chat can show it. */
export const FileContext = createContext<(FileIdentity & {
  uploaded: (target: { groupId: string; channelId: string }) => void;
}) | null>(null);

const errors: Partial<Record<GroupError, string>> = {
  invalid: 'Check the file contents and name. Use one extension and a short, simple name.',
  forbidden: 'Access to this conversation changed.',
  notFound: 'This file is no longer available.',
  conflict: 'The original upload changed or expired. Check the conversation.',
  limitReached: 'Storage or transfer limit reached. Try later or delete an old file.',
  rateLimited: 'Too many transfers. Try again in a minute.',
};

export function transferFile(identity: FileIdentity, request: FileRequest, intent: Intent,
  signal: AbortSignal, file?: File): Promise<Blob> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) return reject(new Error('Canceled'));
    const url = groupsUrl();
    const socket = new WebSocket(url + '?transfer=1');
    socket.binaryType = 'arraybuffer';
    let state: Transfer = { kind: 'challenge' };
    const chunks: ArrayBuffer[] = [];
    // The server ends a stalled transfer sooner, and any after 180 seconds.
    const timer = window.setTimeout(stop, 190_000);
    signal.addEventListener('abort', stop, { once: true });
    socket.onerror = socket.onclose = stop;

    function stop() { advance({ kind: 'stop' }); }
    function advance(event: Parameters<typeof transferStep>[2]) {
      const next = transferStep(state, intent, event);
      if (next === state) return;
      state = next;
      if (next.kind === 'failed' || next.kind === 'stored' || next.kind === 'complete') {
        clearTimeout(timer);
        signal.removeEventListener('abort', stop);
        socket.onclose = socket.onerror = socket.onmessage = null;
        socket.close();
        if (next.kind === 'failed') reject(new Error(errors[next.error] ?? 'Transfer interrupted. Check the conversation before retrying.'));
        else resolve(new Blob(chunks, { type: intent.kind === 'preview' ? 'image/png' : 'application/octet-stream' }));
      }
      return next.kind;
    }

    async function receive(data: unknown) {
      if (data instanceof ArrayBuffer) {
        chunks.push(data);
        advance({ kind: 'chunk', size: data.byteLength });
        return;
      }
      if (typeof data !== 'string' || data.length > 4096) return stop();
      const frame: unknown = JSON.parse(data);
      if (state.kind === 'challenge' || state.kind === 'authenticating') {
        const auth = frame as PresenceServerMessage;
        if (auth.protocolVersion !== PROTOCOL_VERSION) return stop();
        if (auth.type === 'presence:challenge' && typeof auth.nonce === 'string' &&
            advance({ kind: 'challenge' }) === 'signing') {
          const payload = identityChallengePayload('groups', url, auth.nonce);
          const signature = await identity.sign(new TextEncoder().encode(payload));
          if (advance({ kind: 'signed' }) !== 'authenticating') return;
          socket.send(JSON.stringify({ type: 'presence:hello', protocolVersion: PROTOCOL_VERSION,
            publicKey: identity.publicKey, signature: bytesToBase64(signature) } satisfies PresenceClientMessage));
        } else if (auth.type === 'presence:ready' && auth.code === identity.code &&
            advance({ kind: 'authenticated' }) === 'authorizing') {
          socket.send(JSON.stringify({ ...request, actingFor: identity.primary }));
        } else stop();
        return;
      }
      if (!validate(frame)) return stop();
      if (advance({ kind: 'response', reply: frame as FileResponse }) === 'sending') {
        if (!file) return stop();
        for (let i = 0; i < file.size; i += 4096) socket.send(file.slice(i, i + 4096));
      }
    }
    socket.onmessage = event => { void receive(event.data).catch(stop); };
  });
}
