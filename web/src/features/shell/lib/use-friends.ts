import { useMemo } from 'react';
import { useLocation } from 'react-router-dom';
import { sharedGroup } from '@/features/groups/session/directs';
import { useGroups, useNames } from '@/features/groups/session/groups-context';
import { useLive } from '@/features/groups/session/live-context';
import { useSessionState } from '@/hooks/use-session-state';
import { contactsStore } from '@/lib/presence/presence-service';
import { leftRooms } from '@/lib/rooms/left-rooms';
import { friendRows, liveRooms, openWords } from './friend-rows';

/** Your friends in the order of their lists, and the rooms they have open.
 * Connected is false while nobody's presence is known. */
export function useFriends() {
  const { contacts } = useSessionState(contactsStore);
  const { nameOf } = useNames();
  const { presence, roster } = useLive();
  const friends = presence?.friends;
  const { rows, rooms } = useMemo(() => {
    const all = friendRows(contacts, friends, nameOf, roster);
    return { rows: all, rooms: liveRooms(all) };
  }, [contacts, friends, nameOf, roster]);
  return { rows, rooms, connected: !!friends };
}

/** What the way to Home says about open rooms, unless the page shows them. Your own, which you
 * left, is only there. */
export function useRoomsElsewhere() {
  const { rooms } = useFriends();
  const left = useSessionState(leftRooms);
  const { pathname } = useLocation();
  if (pathname === '/') return undefined;
  return openWords(pathname === '/friends' ? [] : rooms, left.length > 0);
}

/** Whether there is no direct message yet, but a friend who can get the first. */
export function useFirstDirect() {
  const { contacts } = useSessionState(contactsStore);
  const { roster, known } = useGroups();
  return known && !roster.some(group => group.direct) && contacts.some(contact => sharedGroup(roster, contact.code));
}
