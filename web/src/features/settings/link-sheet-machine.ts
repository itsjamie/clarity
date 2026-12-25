import type { LinkedDevice } from '@/features/groups/session/groups-machine';
import type { DeviceLink } from '@/generated/protocol';

/** A code for one more device, with what tells it apart from others. */
export interface Code { id: string; text: string }

/**
 * The sheet that links another device to this account.
 *
 * Closed is the start. It keeps the last code, because closing the sheet does
 * not retire it, and somebody may be typing it right now. Open shows that code
 * again while it works, and asks for one otherwise. Asking holds the ticket of
 * its request, so an answer to an earlier one changes nothing: the server took
 * that code back when it made the next. Failed says why there is no code.
 * Showing has a code that waits for a device. Ended had one that works no
 * longer. From failed and ended, again asks for a new one. Linked names the
 * device that came in, and only closing leaves it.
 *
 * Only the server knows what became of a code, and it says so with each list
 * of the devices: which one came in with it, or nothing once it is over. That
 * is so after ten minutes, when the server started again, and when another
 * window made a newer code. A closed sheet hears it too, so it never shows a
 * dead code again. No terminal state.
 */
export type LinkSheet =
  | { kind: 'closed'; last?: Code }
  | { kind: 'asking'; ticket: symbol }
  | { kind: 'failed'; problem: string }
  | { kind: 'showing'; code: Code }
  | { kind: 'ended' }
  | { kind: 'linked'; device: LinkedDevice };

export type LinkSheetEvent =
  | { kind: 'open' | 'again'; ticket: symbol }
  | { kind: 'issued'; ticket: symbol; code: Code }
  | { kind: 'failed'; ticket: symbol; problem: string }
  /** The devices, and the newest code if it is not over. */
  | { kind: 'listed'; devices: readonly LinkedDevice[]; link?: DeviceLink }
  | { kind: 'close' };

export function linkSheetTransition(state: LinkSheet, event: LinkSheetEvent): LinkSheet {
  switch (event.kind) {
    case 'open':
      if (state.kind !== 'closed') return state;
      return state.last ? { kind: 'showing', code: state.last } : { kind: 'asking', ticket: event.ticket };
    case 'again':
      return state.kind === 'failed' || state.kind === 'ended' ? { kind: 'asking', ticket: event.ticket } : state;
    case 'issued':
      return state.kind === 'asking' && state.ticket === event.ticket ? { kind: 'showing', code: event.code } : state;
    case 'failed':
      return state.kind === 'asking' && state.ticket === event.ticket ? { kind: 'failed', problem: event.problem } : state;
    case 'listed': {
      const code = waitingCode(state);
      const { devices, link } = event;
      if (!code || (link?.id === code.id && !link.usedBy)) return state;
      if (state.kind === 'closed') return { kind: 'closed' };
      const publicKey = link?.id === code.id && link.usedBy;
      return publicKey ? { kind: 'linked', device: devices.find(device => device.publicKey === publicKey) ?? { publicKey } } : { kind: 'ended' };
    }
    case 'close':
      if (state.kind === 'closed') return state;
      return state.kind === 'showing' ? { kind: 'closed', last: state.code } : { kind: 'closed' };
  }
}

/** The code that a device could still come in with, on screen or not. */
export function waitingCode(state: LinkSheet): Code | undefined {
  return state.kind === 'showing' ? state.code : state.kind === 'closed' ? state.last : undefined;
}
