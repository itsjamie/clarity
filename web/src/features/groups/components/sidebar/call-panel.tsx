import { Banner } from '@/components/ui/banner';
import { Button, IconButton } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { callTarget } from '../../session/call-state';
import { callEnds } from '../../session/errors';
import { useCallMedia, useCallStatus, useGroups } from '../../session/groups-context';
import { CallAgain } from '../call/call-again';
import { CallProblems } from '../call/call-problems';
import { MicButtons } from '../call/mic-buttons';
import { ShareButton } from '../call/share-button';

/** The call in short, on every page. Quiet leaves problems to the call itself,
 * which is on screen too. */
export function CallPanel({ quiet = false }: { quiet?: boolean }) {
  const { call, roster, go, leaveCall } = useGroups();
  const media = useCallMedia();
  const status = useCallStatus();
  if (call.kind === 'none' || (call.kind === 'failed' && quiet)) return null;
  if (call.kind === 'failed') {
    const { title, text } = callEnds[call.reason];
    return <section className="call-panel" aria-label="Current call">
      <Banner tone="error">{title}. {text}</Banner>
      <div className="call-panel__actions">
        <CallAgain reason={call.reason} size="sm" />
        <Button size="sm" variant="ghost" onClick={leaveCall}>Close</Button>
      </div>
    </section>;
  }
  const target = callTarget(call);
  const group = roster.find(item => item.id === target?.groupId);
  const channel = group?.channels.find(item => item.id === target?.channelId);
  const live = call.kind === 'connected' && media?.snapshot.kind === 'connected' ? media : undefined;
  return (
    <section className="call-panel" aria-label="Current call">
      {live && !quiet && <CallProblems {...live} />}
      <button type="button" className="call-panel__text" data-state={status === 'Connected' ? 'on' : call.kind === 'joining' ? undefined : 'waiting'}
        aria-label={'Open the call in ' + (channel?.name ?? 'this channel')} onClick={() => go({ kind: 'call' })}>
        <Icon name="signal" />
        <span role="status">{status}</span>
        {channel && <small><bdi>{channel.name}</bdi>, <bdi>{group?.name}</bdi></small>}
      </button>
      <div className="call-panel__actions">
        {live && <>
          <MicButtons {...live} />
          <ShareButton {...live} />
        </>}
        <IconButton icon="leave-call" label="Leave call" variant="danger" disabled={call.kind === 'leaving'} onClick={leaveCall} />
      </div>
    </section>
  );
}
