import { useMemo } from 'react';
import type { GroupMember, GroupSnapshot } from '@/generated/protocol';
import { useHeldRow } from '@/hooks/use-held-row';
import { useSessionState } from '@/hooks/use-session-state';
import { inPlace } from '../calls';
import { byCall, byName, byPresence, withCall, type Held } from '../member-list';
import { useGroups, useGroupsSession } from './groups-context';
import { useLive } from './live-context';

/** Who is here and who is not. The people in `calls` and the `others` are
 * online, and the people of a call stand in the order of the sidebar. While
 * nobody tells who is here, there is only `everyone`. A row in use stays where
 * it is: see `useHeldRow` for `hold`. */
export function useMembers({ id, members, channels }: GroupSnapshot) {
  const { held, hold } = useHeldRow<Held>({});
  const { code: you, nameOf } = useGroups();
  const told = !!useLive().roster;
  const split = held.code ? held.online !== undefined : told;
  const { channelId, people } = useOwnCall(id);
  const lists = useMemo(() => {
    const sorted = byName(members, nameOf);
    if (!split) return { calls: [], others: [], offline: [], everyone: sorted };
    const { online, offline } = byPresence(channelId ? withCall(sorted, channelId, people.split(',')) : sorted, held);
    const { calls, others } = byCall(online, channels, held);
    return {
      calls: calls.map(({ channel, members: here }) => ({ channel, members: inPlace(here, member => member.code, { members }, you) })),
      others, offline, everyone: [],
    };
  }, [channelId, channels, held, members, nameOf, people, split, you]);
  return { ...lists, hold };
}

/** A member as you know them: whoever is in your call is here. */
export function useMember({ id }: GroupSnapshot, member: GroupMember) {
  const { channelId, people } = useOwnCall(id);
  return channelId ? withCall([member], channelId, people.split(','))[0]! : member;
}

/** Your call, if it is in this group, and the friend codes of everyone in it.
 * They are one text, so that someone who starts to speak draws nothing again. */
function useOwnCall(groupId: string) {
  const { media } = useGroupsSession();
  const { call } = useGroups();
  const channelId = call.kind === 'connected' && call.groupId === groupId ? call.channelId : undefined;
  const people = useSessionState({
    subscribe: listener => media.subscribe(listener),
    getSnapshot: () => channelId ? media.getSnapshot()?.snapshot.participants.map(person => person.name).join() ?? '' : '',
  });
  return { channelId, people };
}
