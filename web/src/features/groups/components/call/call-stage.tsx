import type { VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';
import type { GroupSnapshot } from '@/generated/protocol';
import { OwnShare } from './own-share';
import { runningShare } from './own-share-words';
import { PersonBadge, PersonTile } from './person-tile';
import { floating, type WindowEvent } from './screen-window-machine';
import { placed } from './stage-layout';
import type { Scene } from './use-scene';
import { WatchedScreen } from './watched-screen';

/** Everything on the stage of a call that has sound. While the call is out of
 * sight only the pictures stay, because one of them may play in its own window. */
export function CallStage({ engine, snapshot, group, shown, scene, onPopped, onShape }: {
  engine: VoiceEngine; snapshot: VoiceSnapshot; group: GroupSnapshot | undefined; shown: boolean; scene: Scene;
  onPopped: (event: WindowEvent) => void; onShape: (id: string, ratio: number) => void;
}) {
  const { plan, people, popped } = scene;
  const watched = snapshot.screens.filter(screen => screen.watching);
  const places = watched.filter(screen => !floating(popped.get(screen.id))).map(screen => screen.id);
  const sharing = plan.own && runningShare(snapshot.sharing);
  return <>
    {watched.map(screen => <WatchedScreen key={screen.id} engine={engine} snapshot={snapshot} screen={screen} windows={popped}
      box={plan.screens[places.indexOf(screen.id)]} onPopped={onPopped} onShape={onShape} />)}
    {shown && plan.own && sharing && <div className="call__own" style={placed(plan.own)}>
      <OwnShare engine={engine} sharing={sharing} form={plan.own.form} picture={plan.own.picture} />
    </div>}
    {shown && plan.people && <ul className="call__people" aria-label="People in the call" data-line={plan.people.line} style={placed(plan.people.box)}
      // The wheel of a mouse turns in one direction only, and the line goes the other way.
      onWheel={plan.people.line && (event => { if (!event.deltaX) event.currentTarget.scrollLeft += event.deltaY; })}>
      {people.map(entry => <PersonTile key={entry.person.identity} engine={engine} group={group} {...entry} tiles={plan.people!} />)}
    </ul>}
  </>;
}

/** Everyone in the bar, while the pictures need all of the stage. */
export function PeopleInBar({ engine, group, shown, more }: { engine: VoiceEngine; group: GroupSnapshot | undefined } & Scene['bar']) {
  return <ul className="call__people-bar" aria-label="People in the call">
    {shown.map(entry => <PersonBadge key={entry.person.identity} engine={engine} group={group} {...entry} />)}
    {more > 0 && <li className="call__more">+{more}<span className="sr-only"> more</span></li>}
  </ul>;
}
