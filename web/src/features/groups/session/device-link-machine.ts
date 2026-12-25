import type { GroupResponse } from '@/generated/protocol';
import type { Outcome } from './command-outcome';

/** The numbers of the two requests on the socket of a device link. */
export const ASK = 1;
export const REDEEM = 2;

/**
 * This browser redeems the code that another device shows. It does that on a
 * socket of its own, so the groups on screen stay as they are until it worked,
 * and it works for a browser whose own account is refused.
 *
 * Challenge, signing and authenticating prove which device this is. Asking
 * wants the list of groups only because every answer, a refusal too, tells
 * whether the server knows links. An older one ends as outdated, because it
 * would close the socket on the code. Redeeming has sent the code. Linked names
 * the account that this device may use now, and what that account calls itself.
 * Failed says how the command ended otherwise: refused by the server, unsent
 * when the socket went before the code was on it, and unconfirmed after that.
 * Both are terminal, so a late signature or answer changes nothing. A frame
 * that does not fit, a closed socket and a timeout all stop it. A code belongs
 * to the first device that used it, so this one may send it once more.
 */
export type DeviceLink =
  | { kind: 'challenge' | 'signing' | 'authenticating' | 'asking' | 'redeeming' }
  | { kind: 'linked'; publicKey: string; name?: string }
  | { kind: 'failed'; outcome: Exclude<Outcome, { kind: 'done' }> };

export type DeviceLinkEvent =
  | { kind: 'challenge' | 'signed' | 'authenticated' | 'stop' }
  | { kind: 'response'; response: GroupResponse };

export function deviceLinkTransition(state: DeviceLink, event: DeviceLinkEvent): DeviceLink {
  if (state.kind === 'linked' || state.kind === 'failed') return state;
  if (state.kind === 'challenge' && event.kind === 'challenge') return { kind: 'signing' };
  if (state.kind === 'signing' && event.kind === 'signed') return { kind: 'authenticating' };
  if (state.kind === 'authenticating' && event.kind === 'authenticated') return { kind: 'asking' };
  const stopped: DeviceLink = { kind: 'failed', outcome: state.kind === 'redeeming' ? { kind: 'unconfirmed' } : { kind: 'unsent', reason: 'offline' } };
  if (event.kind !== 'response') return stopped;
  const { requestId, result, links } = event.response;
  if (state.kind === 'asking' && requestId === ASK) {
    return links ? { kind: 'redeeming' } : { kind: 'failed', outcome: { kind: 'unsent', reason: 'outdated' } };
  }
  if (state.kind !== 'redeeming' || requestId !== REDEEM) return stopped;
  if (result.type === 'error') return { kind: 'failed', outcome: { kind: 'refused', error: result.error } };
  if (result.reply.type !== 'deviceLinked') return stopped;
  const { publicKey, name } = result.reply;
  return { kind: 'linked', publicKey, ...(name && { name }) };
}
