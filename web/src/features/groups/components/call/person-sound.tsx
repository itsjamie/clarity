import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { useCallMedia, useGroups } from '../../session/groups-context';
import { offerOf } from './offer';
import { WatchButton } from './watch-button';

const percent = (value: number) => value + '%';

/** What you hear of someone in your call, and the screen they share. On their
 * card, and only for you. */
export function PersonSound({ code, close }: { code: string; close: () => void }) {
  const { call, go } = useGroups();
  const media = useCallMedia();
  if (call.kind !== 'connected' || media?.snapshot.kind !== 'connected') return null;
  const { engine, snapshot } = media;
  const person = snapshot.participants.find(entry => !entry.local && entry.name === code);
  if (!person) return null;
  const { identity, volume, locallyMuted } = person;
  const screen = snapshot.screens.find(entry => entry.identity === identity);
  const offer = offerOf(person, snapshot, undefined);
  return (
    <div className="person-sound">
      <Slider label="Voice volume" value={volume} format={percent} disabled={locallyMuted} onChange={value => engine.volume(identity, value)} />
      {screen?.watching && screen.hasAudio &&
        <Slider label="Screen volume" value={screen.volume} format={percent} onChange={value => engine.screenVolume(screen.id, value)} />}
      <Switch label="Mute for me" checked={locallyMuted} onChange={on => engine.localMute(identity, on)} />
      {offer.kind === 'watch' && <WatchButton offer={offer} size="sm" icon="eye" onWatch={instead => {
        close();
        engine.watch(offer.id, true, instead);
        go({ kind: 'call' });
      }}>Watch screen</WatchButton>}
    </div>
  );
}
