import type { FriendPresence, GroupMember, GroupSnapshot } from '@/generated/protocol';
import { useSessionState } from '@/hooks/use-session-state';
import type { Contact } from '@/lib/identity/contacts-store';
import { contactsStore } from '@/lib/presence/presence-service';
import { useLive } from './live-context';

/** What is known about whether someone is here. A direct message does not tell,
 * so this asks your friends and the groups you share. Not knowing is not the
 * same as offline: most groups only show who agreed to be seen. */
export function peerPresence(
  code: string, roster: readonly GroupSnapshot[], contacts: readonly Contact[], friends: readonly FriendPresence[] | undefined,
): 'online' | 'offline' | 'none' {
  const seen = roster.some(group => !group.direct && group.members.some(member => member.code === code && member.online && !member.blocked));
  const friend = contacts.some(contact => contact.code === code && contact.confirmed)
    ? friends?.find(item => item.code === code) : undefined;
  return seen || friend?.online ? 'online' : friend ? 'offline' : 'none';
}

/** Whether people are here, for as long as this is on screen. */
export function usePeerPresence() {
  const { contacts } = useSessionState(contactsStore);
  const { presence, roster = [] } = useLive();
  return (code: string) => peerPresence(code, roster, contacts, presence?.friends);
}

/** The same for the members of a group. It lists everyone, so whoever is not
 * here is offline, or hides. A blocked person never counts as here. */
export function useMemberPresence() {
  const told = !!useLive().roster;
  return ({ online, blocked }: GroupMember) => !told ? 'none' : online && !blocked ? 'online' : 'offline';
}
