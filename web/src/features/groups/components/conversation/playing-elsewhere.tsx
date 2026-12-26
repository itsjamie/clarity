import { useSyncExternalStore } from 'react';
import { Button, IconButton } from '@/components/ui/button';
import { useGroups, useGroupsSession } from '../../session/groups-context';
import { lengthOf, playTime } from '../../session/media-words';

/** The voice message that someone listens to while its card is not on the page:
 * the way back to it, and the end of it. */
export function PlayingElsewhere() {
  const session = useGroupsSession();
  const { player } = session;
  const { roster, nameOf, go } = useGroups();
  const state = useSyncExternalStore(player.subscribe, () => player.elsewhere);
  if (!state || state.clip.from instanceof Blob) return null;
  const { clip, at } = state;
  const { groupId, channelId } = state.clip.from.at;
  const group = roster.find(({ id }) => id === groupId);
  const channel = group?.channels.find(({ id }) => id === channelId);
  if (!group || !channel) return null;
  const { direct } = group;
  const paused = state.kind === 'paused';
  return <div className="elsewhere" role="group" aria-label="Now playing">
    <IconButton icon={paused ? 'play' : 'pause'} label={paused ? 'Play' : 'Pause'} size="sm" onClick={() => player.press(clip)} />
    <Button size="sm" variant="ghost" className="elsewhere__place" onClick={() => {
      go(direct ? { kind: 'direct', groupId } : { kind: 'conversation', groupId, channelId });
      // Someone who is there already looks at the results of a search.
      session.turn({ type: 'history', groupId, channelId });
    }}>Voice message {direct ? 'with' : 'in'} <bdi>{direct ? nameOf(direct.peer) : '#' + channel.name}</bdi></Button>
    <span className="voice__time">{playTime(at / 1_000)}<span className="voice__of"> / {lengthOf(clip.milliseconds)}</span></span>
    <IconButton icon="close" label="Stop listening" size="sm" onClick={player.stop} />
  </div>;
}
