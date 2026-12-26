import { useCallback, useReducer, useRef, useState } from 'react';
import { screenWindows } from './screen-window-machine';
import { Button, IconButton } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { PaneHeader } from '@/components/ui/pane-header';
import type { GroupSnapshot } from '@/generated/protocol';
import { touchFirst, usePhone, useWide } from '@/hooks/use-media';
import { usePageTitle } from '@/hooks/use-page-title';
import { usePaneFocus } from '@/hooks/use-pane-focus';
import { useSize } from '@/hooks/use-size';
import { callTarget } from '../../session/call-state';
import { conversationKey } from '../../session/channel-machine';
import { callEnds } from '../../session/errors';
import { useCallMedia, useCallStatus, useGroups } from '../../session/groups-context';
import type { Destination } from '../../session/place-machine';
import { ConversationPane } from '../conversation/conversation-pane';
import { MembersPanel, membersPanel } from '../conversation/members-panel';
import { CallAgain } from './call-again';
import { CallBar } from './call-bar';
import { CallProblems } from './call-problems';
import { CallStage, PeopleInBar } from './call-stage';
import { usePersonFocus } from './use-person-focus';
import { useScene } from './use-scene';

type Side = 'chat' | 'members';

/** The call while it is on screen. It stays mounted for the whole call, because
 * a screen that was popped out plays from here. Hidden, it holds only those. */
export function CallView({ shown, onBack }: { shown: boolean; onBack?: () => void }) {
  const { call, again, code, roster, places } = useGroups();
  const media = useCallMedia();
  const phone = usePhone();
  const wide = useWide();
  const [side, setSide] = useState<Side>();
  const columns = useRef<HTMLDivElement>(null);
  const main = useRef<HTMLDivElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const size = useSize(stage);
  /** The shapes of pictures that arrived and their individual windows. */
  const [ratios, setRatios] = useState<Record<string, number>>({});
  const [popped, onPopped] = useReducer(screenWindows, new Map());
  const onShape = useCallback((id: string, ratio: number) => setRatios(old => old[id] === ratio ? old : { ...old, [id]: ratio }), []);

  const live = call.kind === 'connected' && media?.snapshot.kind === 'connected' ? media : undefined;
  const target = callTarget(call) ?? again;
  const group = roster.find(item => item.id === target?.groupId);
  const channel = group?.channels.find(item => item.id === target?.channelId);
  const scene = useScene({ snapshot: live?.snapshot, group, you: code, size, ratios, popped });
  const status = useCallStatus();
  usePersonFocus(main, shown, live?.snapshot.screens.filter(screen => screen.watching).map(screen => screen.identity) ?? []);
  const toggle = (next: Side) => {
    setSide(side === next ? undefined : next);
    if (side === next || next !== 'chat' || touchFirst()) return;
    requestAnimationFrame(() => columns.current?.querySelector('textarea')?.focus());
  };
  return (
    <section className="call" aria-label="Call" hidden={!shown}>
      {/* Without sound the stage says what goes on. */}
      {shown && <Header title={channel?.name ?? 'Call'} group={group?.name} people={live?.snapshot.participants.length}
        status={live && status !== 'Connected' ? status : undefined} onBack={onBack} side={side} onSide={group && !phone ? toggle : undefined} />}
      <div ref={columns} className="call__columns">
        <div ref={main} className="call__main" data-watching={!!scene?.plan.screens.length || undefined}>
          {shown && live && <div className="call__notes"><CallProblems {...live} /></div>}
          <div ref={stage} className="call__stage">
            {live && scene && <CallStage {...live} group={group} shown={shown} scene={scene} onPopped={onPopped} onShape={onShape} />}
            {shown && !live && <Waiting channel={channel?.name} />}
          </div>
          {shown && call.kind !== 'failed' && <CallBar live={live}>
            {live && scene && !scene.plan.people && <PeopleInBar engine={live.engine} group={group} {...scene.bar} />}
          </CallBar>}
        </div>
        {shown && !phone && group && side === 'chat' && <Chat group={group} recent={places.recent} />}
        {shown && !phone && group && side === 'members' && <MembersPanel group={group} onClose={wide ? undefined : () => setSide(undefined)} />}
      </div>
    </section>
  );
}

/** The last open text channel of the group, next to its call. */
function Chat({ group, recent }: { group: GroupSnapshot; recent: readonly Destination[] }) {
  const last = recent.find(place => place.groupId === group.id);
  const texts = group.channels.filter(item => item.kind === 'text');
  const channel = (last?.kind === 'conversation' ? texts.find(item => item.id === last.channelId) : undefined) ?? texts[0];
  return <div className="call__side">
    {channel ? <ConversationPane key={conversationKey({ groupId: group.id, channelId: channel.id })} group={group} channel={channel} beside />
      : <EmptyState icon="hash" title="No text channels yet">Messages go in channels.</EmptyState>}
  </div>;
}

function Header({ title, group, people, status, onBack, side, onSide }: {
  title: string; group?: string; people?: number; status?: string; onBack?: () => void; side?: Side; onSide?: (side: Side) => void;
}) {
  usePageTitle(title, group);
  const heading = usePaneFocus();
  return <PaneHeader icon="speaker" title={title} titleRef={heading} onBack={onBack} meta={<>
    {group && <bdi>{group}</bdi>}
    {people !== undefined && (group ? ', ' : '') + people + ' here'}
  </>} status={status && <span className="call__status" role="status">{status}</span>}>
    {onSide && <>
      <IconButton icon="chat" label="Chat" pressed={side === 'chat'} onClick={() => onSide('chat')} />
      <IconButton icon="people" label="Members" pressed={side === 'members'} aria-controls={membersPanel} onClick={() => onSide('members')} />
    </>}
  </PaneHeader>;
}

/** What to say while there is no sound yet, or no more. */
function Waiting({ channel }: { channel: string | undefined }) {
  const { call, leaveCall } = useGroups();
  if (call.kind === 'failed') {
    const { title, text } = callEnds[call.reason];
    return <div className="call__waiting" role="alert">
      <EmptyState icon="warning" title={title} actions={<>
        <CallAgain reason={call.reason} variant="primary" size="lg" />
        <Button size="lg" onClick={leaveCall}>Close</Button>
      </>}>{text}</EmptyState>
    </div>;
  }
  if (call.kind === 'leaving' || call.kind === 'none') return <div className="call__waiting"><EmptyState icon="speaker" busy title="Leaving…" /></div>;
  return <div className="call__waiting">
    {call.kind === 'reconnecting'
      ? <EmptyState icon="speaker" busy title="Reconnecting…">Nobody hears you meanwhile. This keeps trying for up to a minute, and you come back muted.</EmptyState>
      : <EmptyState icon="speaker" busy title={channel ? 'Joining ' + channel + '…' : 'Joining…'}>
        You start muted. People in the channel see you, even if you hide when you are online.</EmptyState>}
  </div>;
}
