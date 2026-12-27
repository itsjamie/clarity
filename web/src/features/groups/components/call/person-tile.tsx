import { useRef, type CSSProperties } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Button, IconButton, type ButtonSize } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { Tooltip } from '@/components/ui/tooltip';
import type { VoiceEngine } from '@/features/voice/voice-engine';
import type { GroupSnapshot } from '@/generated/protocol';
import { useGroups } from '../../session/groups-context';
import { PersonCard } from '../conversation/member-card';
import type { CallPerson } from './call-people';
import type { Offer } from './offer';
import { OwnPicture } from './own-share';
import { shareWords, type RunningShare } from './own-share-words';
import { MicState, SharePill } from './person-state';
import type { Tiles } from './stage-layout';
import { WatchButton } from './watch-button';

interface PersonProps {
  engine: VoiceEngine; group: GroupSnapshot | undefined; person: CallPerson; offer: Offer;
  /** What you share, instead of your face. */
  own: RunningShare | undefined;
}

/** One person in the call. All of the tile opens their card, which has their
 * volume. Watching a screen is always your own choice. */
export function PersonTile({ engine, group, person, offer, own, note, tiles }: PersonProps & {
  note: string | undefined; tiles: Pick<Tiles, 'form' | 'width' | 'height' | 'face'>;
}) {
  const { nameOf } = useGroups();
  const tile = useRef<HTMLLIElement>(null);
  const name = nameOf(person.name);
  const tall = tiles.form === 'tall';
  const side = tall ? 'bottom' : 'top';
  const { width, height, face } = tiles;
  const sharing = own && shareWords(own).title;
  // In one line there is no room for a second ring inside the frame.
  const avatar = <Avatar name={name} size={face} speaking={tall && person.speaking} />;
  return (
    <li ref={tile} className="person-tile" data-form={tiles.form} data-who={person.identity} data-speaking={person.speaking || undefined}
      style={{ width, height } satisfies CSSProperties}>
      <span className="person-tile__face">
        {own ? <OwnPicture key={own.source.track.id} sharing={own} room={{ width: tall ? width - 24 : 50, height: face }}>{avatar}</OwnPicture> : avatar}
        {tall && <SharePill screen={person.screen} />}
      </span>
      <span className="person-tile__name">
        <span className="person-tile__who">
          <MicState person={person} />
          <PersonCard group={group} code={person.name} side={side} align="center" contextFor={tile}
            trigger={props => <Tooltip label={sharing ?? ''} side={side} off={!sharing || props['aria-expanded']}>
              <button type="button" {...props} className="person-tile__open" aria-description={sharing}><bdi>{name}</bdi></button>
            </Tooltip>} />
          <ChangedVolume person={person} />
        </span>
        {person.local && <small>(you)</small>}
      </span>
      {!tall && (offer.kind === 'none' || person.screen === 'paused') && <SharePill screen={person.screen} narrow={width < 280} />}
      {tall && note && <small className="person-tile__note">{note}</small>}
      <WatchButtons engine={engine} offer={offer} name={name} size={height >= 240 ? 'md' : 'sm'} paused={person.screen === 'paused'} />
    </li>
  );
}

/** One person as an avatar in the bar, while the pictures need all of the stage. */
export function PersonBadge({ engine, group, person, offer, own }: PersonProps) {
  const { nameOf } = useGroups();
  const badge = useRef<HTMLLIElement>(null);
  const name = nameOf(person.name);
  const { screen, deafened, muted, locallyMuted } = person;
  const sharing = own && shareWords(own).title;
  const words = [name + (person.local ? ' (you)' : ''), deafened ? 'Deafened' : muted && 'Muted', locallyMuted && 'Muted for you',
    !own && screen && (screen === 'live' ? 'Sharing a screen' : 'Screen paused')].filter(Boolean).join(', ');
  const mark = screen ? 'pause' : locallyMuted ? 'speaker-off' : deafened ? 'headphones-off' : muted ? 'mic-off' : undefined;
  const avatar = <Avatar name={name} size={36} speaking={person.speaking} />;
  return (
    <li ref={badge} className="person-badge" data-who={person.identity}>
      <PersonCard group={group} code={person.name} side="top" align="start" contextFor={badge} trigger={props =>
        <Tooltip label={words} note={sharing} side="top" off={props['aria-expanded']}>
          <button type="button" {...props} className="person-badge__open" aria-label={words} aria-description={sharing}>
            {own ? <OwnPicture key={own.source.track.id} sharing={own} room={{ width: 64, height: 36 }}>{avatar}</OwnPicture> : avatar}
            {screen === 'live' ? <SharePill screen={screen} /> : mark && <span className="person-badge__mark" data-screen={screen}><Icon name={mark} size={12} /></span>}
          </button>
        </Tooltip>} />
      <WatchButtons engine={engine} offer={offer} name={name} paused={screen === 'paused'} />
    </li>
  );
}

function ChangedVolume({ person: { volume, locallyMuted } }: { person: CallPerson }) {
  if (volume === 100 || locallyMuted) return null;
  return <span className="person-tile__volume"><Icon name={volume === 0 ? 'speaker-off' : 'speaker'} size={14} /><span className="sr-only">Volume </span>{volume}%</span>;
}

function WatchButtons({ engine, offer, name, paused, size = 'sm' }: { engine: VoiceEngine; offer: Offer; name: string; paused: boolean; size?: ButtonSize }) {
  if (offer.kind === 'none') return null;
  const { id } = offer;
  return <span className="person-tile__actions">
    {offer.kind === 'watch' ? <WatchButton offer={offer} align="center" size={size} variant={paused ? 'neutral' : 'primary'} aria-label={'Watch ' + name}
      onWatch={instead => engine.watch(id, true, instead)}>Watch</WatchButton>
      : <>
        <Button size={size} onClick={() => {
          if (offer.place.kind === 'popup') offer.place.host.close();
          else void document.exitPictureInPicture().catch(() => undefined);
        }}>Bring back</Button>
        <IconButton size={size} icon="close" label={'Stop watching ' + name} onClick={() => engine.watch(id, false)} />
      </>}
  </span>;
}
