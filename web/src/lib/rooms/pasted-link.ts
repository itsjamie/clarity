import { groupCode, parseAppLink, writeAppLink } from './app-link';
import { findInviteLink } from './invite-link';

/** What somebody pasted, by what it opens. The host is missing when that is on
 * this server. Broken is some other address, or one that lost its end. */
export type PastedLink =
  | { kind: 'room'; url: string; host?: string }
  | { kind: 'group' | 'device'; url: string; code: string; host?: string }
  | { kind: 'broken' };

/** Reads the link to a room, to a group or for a device, and the bare code of
 * an invitation. Nothing for any other text. */
export function readPastedLink(text: string, origin = window.location.origin): PastedLink | undefined {
  const bare = groupCode(text);
  const link = bare ? { kind: 'group' as const, origin, code: bare } : parseAppLink(text);
  if (link) return { kind: link.kind, url: writeAppLink(link), code: link.code, ...elsewhere(link.origin, origin) };
  const room = findInviteLink(text, origin);
  if (room) return { kind: 'room', url: room.url, ...elsewhere(new URL(room.url).origin, origin) };
  return /^https?:\/\//iu.test(text.trim()) ? { kind: 'broken' } : undefined;
}

const elsewhere = (origin: string, here: string) => origin === here ? undefined : { host: new URL(origin).host };
