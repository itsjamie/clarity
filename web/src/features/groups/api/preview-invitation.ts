import validate from '@/generated/invitation-preview-validator.js';
import type { ApiError, InvitationPreview, InvitationRequest } from '@/generated/protocol';

/** A network can swallow a question without a word, and nobody waits for ever. */
const TIMEOUT_MS = 15_000;

/** What the server tells about the group behind a code. Empty for a server from
 * before it told anything: the code may work, and joining finds out. */
export type Offer = Partial<InvitationPreview>;

export type Previewed =
  | { kind: 'offered'; offer: Offer }
  | { kind: 'gone' }
  | { kind: 'unreached'; why: 'offline' | 'busy' };

/** Asks where an invitation leads. It needs no profile, uses nothing up and
 * never rejects. */
export async function previewInvitation(code: string, signal?: AbortSignal): Promise<Previewed> {
  const asking = new AbortController();
  const stop = () => asking.abort();
  const late = window.setTimeout(stop, TIMEOUT_MS);
  signal?.addEventListener('abort', stop);
  const found = await ask(code, asking.signal);
  window.clearTimeout(late);
  // It may have stopped in the middle of the answer.
  return asking.signal.aborted ? { kind: 'unreached', why: 'offline' } : found;
}

/** The code goes into the body, so no address has it. */
async function ask(code: string, signal: AbortSignal): Promise<Previewed> {
  let response: Response;
  try {
    response = await fetch('/api/v1/groups/invitation', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      credentials: 'same-origin',
      cache: 'no-store',
      signal,
      body: JSON.stringify({ code } satisfies InvitationRequest),
    });
  } catch {
    return { kind: 'unreached', why: 'offline' };
  }
  // A proxy in front of the server may answer with a page of its own.
  const body: unknown = await response.json().catch(() => undefined);
  if (response.ok && validate(body)) return { kind: 'offered', offer: body as InvitationPreview };
  if (response.status !== 404) return { kind: 'unreached', why: 'busy' };
  return (body as Partial<ApiError> | undefined)?.code === 'invitation_not_found' ? { kind: 'gone' } : { kind: 'offered', offer: {} };
}
