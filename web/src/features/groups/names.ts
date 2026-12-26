import type { GroupSnapshot, SharedName } from '@/generated/protocol';
import { contactName, friendName, type Contact } from '@/lib/identity/contacts-store';

/** "Mara, Dan and Noor". */
export const listFormat = new Intl.ListFormat('en-GB', { type: 'conjunction' });

export interface Names {
  /** What to call someone: your contact name for them, the name they share with
   * their groups and friends, or their friend code. Never blank. */
  nameOf: (code: string) => string;
  /** Your own name for someone. */
  contactName: (code: string) => string | undefined;
  /** What someone calls themselves. Two people can choose the same name, so
   * show the code as well where someone decides whether to trust a person. */
  sharedName: (code: string) => string | undefined;
  /** Who wrote a message in a group. */
  author: (group: GroupSnapshot, code: string) => Author;
}

export interface Author {
  name: string;
  /** They left the group. Offer the code, on hover or in the description. */
  former: boolean;
}

/**
 * Resolves names from the contacts and the last confirmed roster. A blank name
 * counts as missing. Every place that names a person uses this, so one person
 * has the same name everywhere. Build it once per change of its arguments.
 *
 * `you` names this account until the server has a name for it. `listed` holds
 * names that arrive outside the roster, such as with the block list or with
 * friend requests.
 */
export function resolveNames(
  contacts: readonly Contact[],
  groups: readonly GroupSnapshot[],
  you?: { code: string; name: string },
  listed: readonly SharedName[] = [],
): Names {
  // The first name for a code stays.
  const shared = new Map<string, string>();
  const add = (code: string, name?: string) => {
    const given = name?.trim();
    if (given && !shared.has(code)) shared.set(code, given);
  };
  const directs = groups.flatMap(group => group.direct ?? []);
  const members = groups.flatMap(group => group.members);
  for (const member of members) add(member.code, member.name);
  for (const { peer, name, state } of directs) if (state !== 'archived') add(peer, name);
  // A friend's name is as old as the last time the server told about them.
  for (const { code } of contacts) add(code, friendName(contacts, code));
  // These are from when a conversation ended, or someone was banned or
  // blocked. They may use another name by now.
  for (const { peer, name } of directs) add(peer, name);
  for (const { code, name } of [...groups.flatMap(group => group.banNames ?? []), ...listed]) add(code, name);
  if (you) add(you.code, you.name);

  const names = {
    contactName: (code: string) => contactName(contacts, code),
    sharedName: (code: string) => shared.get(code),
    nameOf: (code: string) => contactName(contacts, code) ?? shared.get(code) ?? code,
    author: (group: GroupSnapshot, code: string) => {
      const here = !!group.direct || code === you?.code || group.members.some(member => member.code === code);
      return { name: here ? names.nameOf(code) : contactName(contacts, code) ?? friendName(contacts, code) ?? 'Former member', former: !here };
    },
  };
  return names;
}
