/** A link into a group, `https://host/join#<32 hex>`, or for another device,
 * `https://host/link#<10 characters>`. What follows the `#` lets its owner
 * into a group or an account, so it never belongs in a log, an address that is
 * sent or permanent storage.
 *
 * The desktop app reads links in `links.rs` by the same rules, and
 * `generated/app-links.json` holds both to them. */
export interface AppLink {
  kind: 'group' | 'device';
  /** As a browser writes it, so two links to one server have the same one. */
  origin: string;
  /** As {@link groupCode} or {@link deviceCode} writes it. */
  code: string;
}

/** The code of an invitation as somebody typed or pasted it. Spaces, quotes
 * and the like around it are left out. */
export function groupCode(text: string): string | null {
  const code = text.replace(/^[^0-9A-Za-z]+|[^0-9A-Za-z]+$/g, '').toLowerCase();
  return /^[0-9a-f]{32}$/.test(code) ? code : null;
}

/** The code for a device as somebody typed or pasted it, in capitals and
 * without the dash. No letter in it looks like a digit. */
export function deviceCode(text: string): string | null {
  const code = text.replace(/[^0-9A-Za-z]/g, '').toUpperCase();
  return /^[2-9A-HJKMNP-TV-Z]{10}$/.test(code) ? code : null;
}

/** A code for a device as people see it: `K7QM4-RTX9P`. */
export const shownDeviceCode = (code: string) => code.slice(0, 5) + '-' + code.slice(5);

export const writeAppLink = ({ kind, origin, code }: AppLink) => `${origin}/${kind === 'group' ? 'join' : 'link'}#${code}`;

/** The one link in what somebody pasted. The same link twice is fine, but
 * nobody can say which of two different links is meant.
 *
 * Text may stand around a link. What is inside another address does not count,
 * because that address leads somewhere else than it looks. A text without any
 * `://` is read as if its first word began with `https://`.
 *
 * `read` gets `https` or `http` and all that follows the `://`. It returns
 * the link that begins there and what is behind it. `write` tells links apart. */
export function onlyLink<Link>(
  text: string,
  read: (scheme: string, address: string) => { link: Link; behind: string } | null,
  write: (link: Link) => string,
): Link | null {
  let rest = text.includes('://') ? text : 'https://' + text.replace(/^[^\p{Alphabetic}\p{N}]+/u, '');
  let found: Link | null = null;
  for (let at = rest.indexOf('://'); at >= 0; at = rest.indexOf('://')) {
    const address = rest.slice(at + 3);
    const scheme = /https?$/i.exec(rest.slice(0, at))?.[0].toLowerCase();
    const next = scheme ? read(scheme, address) : null;
    if (next) {
      if (found && write(found) !== write(next.link)) return null;
      found = next.link;
      rest = next.behind;
    } else {
      const end = address.search(/[\s<>"]/);
      rest = end < 0 ? '' : address.slice(end);
    }
  }
  return found;
}

export const parseAppLink = (text: string): AppLink | null => onlyLink(text, readAddress, writeAppLink);

/** Reads one address, which has to look exactly like a link of ours. A browser
 * would forgive more, such as `/x/../join` or `\` for `/`, but then a link does
 * not lead where people think. Without `@` nothing can stand in front of the
 * server. */
function readAddress(scheme: string, address: string): { link: AppLink; behind: string } | null {
  const parts = /^([0-9A-Za-z._:[\]\u0080-\uffff-]*)\/(join|link)\/?#([0-9A-Za-z-]*)/.exec(address);
  if (!parts) return null;
  const [whole, host, page, typed] = parts as unknown as [string, string, string, string];
  const kind = page === 'join' ? 'group' : 'device';
  const code = kind === 'group' ? groupCode(typed) : deviceCode(typed);
  const server = scheme + '://' + host;
  if (!code || !URL.canParse(server)) return null;
  return { link: { kind, origin: new URL(server).origin, code }, behind: address.slice(whole.length) };
}
