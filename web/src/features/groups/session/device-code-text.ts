import { deviceCode, groupCode, parseAppLink } from '@/lib/rooms/app-link';
import { normalizeFriendCode } from '@/lib/identity/friend-code';

/** What someone typed or pasted as the code of another device: the code, also
 * out of its link, or what is wrong with it. */
export function readDeviceCode(text: string, origin = window.location.origin): { code: string } | { problem: string } {
  const link = parseAppLink(text);
  if (link?.kind === 'device' && link.origin === origin) return link;
  if (link?.kind === 'device') return { problem: 'This code is for ' + new URL(link.origin).host + '. Open its link instead.' };
  if (link || groupCode(text)) return { problem: 'This is an invitation to a group. The other device shows its code under Linked devices.' };
  const code = deviceCode(text);
  if (code) return { code };
  // Without its prefix a friend code could as well be a code that lost its end.
  return { problem: /^\W*clr/i.test(text) && normalizeFriendCode(text) ? 'This is a friend code. The other device shows its code under Linked devices.'
    : 'That isn’t the whole code. It looks like K7QM4-RTX9P.' };
}
