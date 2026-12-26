import { useSyncExternalStore } from 'react';
import { useGroupsSession } from '../../session/groups-context';
import { idle } from '../../session/player-machine';

/** What the player does with one voice message. Others have no part in it. */
export function usePlayer(id: string) {
  const { player } = useGroupsSession();
  return useSyncExternalStore(player.subscribe, () => {
    const state = player.getSnapshot();
    return 'clip' in state && state.clip.id === id ? state : idle;
  });
}
