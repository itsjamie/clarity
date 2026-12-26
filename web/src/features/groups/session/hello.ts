import { PROTOCOL_VERSION } from '@/config/environment';
import type { PresenceClientMessage } from '@/generated/protocol';
import { identityChallengePayload } from '@/lib/identity/identity-challenge';
import { bytesToBase64 } from '@/lib/identity/identity-store';

/** Who opens a socket to the groups. The code is what the server has to call
 * this device once it believes that. */
export interface Signer {
  publicKey: string;
  code: string;
  sign: (payload: Uint8Array) => Promise<Uint8Array>;
}

/** The answer to the challenge of a socket to the groups, ready to send. */
export async function hello({ publicKey, sign }: Signer, url: string, nonce: string) {
  const signature = await sign(new TextEncoder().encode(identityChallengePayload('groups', url, nonce)));
  return JSON.stringify({
    type: 'presence:hello', protocolVersion: PROTOCOL_VERSION, publicKey, signature: bytesToBase64(signature),
  } satisfies PresenceClientMessage);
}
