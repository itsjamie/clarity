import { useState } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Button, IconButton } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { Menu, MenuItem, MenuSeparator } from '@/components/ui/menu';
import { PaneHeader } from '@/components/ui/pane-header';
import type { GroupSnapshot } from '@/generated/protocol';
import { useInviteCopy } from '@/hooks/use-invite-copy';
import { usePageTitle } from '@/hooks/use-page-title';
import { usePaneFocus } from '@/hooks/use-pane-focus';
import { conversationKey, sameConversation, type Conversation } from '../../session/channel-machine';
import { useGroups, useGroupsSession } from '../../session/groups-context';
import { ConfirmCommand } from '../confirm-command';
import { BlockPerson } from '../settings/block-person';
import { DirectRequest } from '../settings/direct-request';
import { ConversationPane } from './conversation-pane';

/** Everything between you and one other person: a request, the conversation,
 * or what is left of it. */
export function DirectPane({ group, onBack }: { group: GroupSnapshot; onBack?: () => void }) {
  const channel = group.channels.find(item => item.kind === 'text');
  const { state } = group.direct!;
  if (state === 'incoming' || state === 'outgoing' || !channel) return <DirectRequest key={group.id} group={group} onBack={onBack} />;
  const at = { groupId: group.id, channelId: channel.id };
  if (state === 'archived') return <Archive key={conversationKey(at)} group={group} at={at} onBack={onBack} />;
  return <ConversationPane key={conversationKey(at)} group={group} channel={channel} onBack={onBack} actions={<DirectMenu group={group} />} />;
}

function DirectMenu({ group }: { group: GroupSnapshot }) {
  const { nameOf } = useGroups();
  const { write } = useInviteCopy();
  const [asked, ask] = useState<'end' | 'block'>();
  const { peer } = group.direct!;
  const name = nameOf(peer);
  return <>
    <Menu align="end" trigger={props => <IconButton {...props} icon="more" label="More" />}>
      <MenuItem icon="copy" onSelect={() => void write(peer)}>Copy friend code</MenuItem>
      <MenuSeparator />
      <MenuItem danger icon="leave" onSelect={() => ask('end')}>End conversation</MenuItem>
      <MenuItem danger icon="eye-off" onSelect={() => ask('block')}>Block</MenuItem>
    </Menu>
    {asked === 'end' && <ConfirmCommand title={'End your conversation with ' + name + '?'} confirm="End conversation" command={{ type: 'endDirect', id: group.id }}
      body="You lose access to it now, and they keep a copy that they can read. Writing again needs a new request." onClose={() => ask(undefined)} />}
    {asked === 'block' && <BlockPerson code={peer} onClose={() => ask(undefined)} />}
  </>;
}

/** The copy that someone keeps after the other person ended a conversation. It
 * opens only when asked, each time. */
function Archive({ group, at, onBack }: { group: GroupSnapshot; at: Conversation; onBack?: () => void }) {
  const session = useGroupsSession();
  const { nameOf, chat } = useGroups();
  const [erasing, erase] = useState(false);
  const { peer, endedAt } = group.direct!;
  const name = nameOf(peer);
  const ended = endedAt === undefined ? undefined : new Date(endedAt * 1000).toLocaleDateString(undefined, { dateStyle: 'long' });
  const channel = group.channels.find(item => item.id === at.channelId)!;
  const question = erasing && <ConfirmCommand title={'Erase your copy of the messages with ' + name + '?'} confirm="Erase messages" onClose={() => erase(false)}
    command={{ type: 'eraseArchive', id: group.id }} body={'The conversation ended' + (ended ? ' on ' + ended : '') + '. This removes what is left of it from the server for good.'} />;
  if (chat.kind !== 'closed' && sameConversation(chat.query, at)) return <>
    <ConversationPane group={group} channel={channel} onBack={onBack} ending={
      <div className="conversation__ended">
        <p>This conversation ended{ended && ' on ' + ended}.</p>
        <p className="quiet">You and whoever runs the server can still read it. To write again, message <bdi>{name}</bdi> from a group you share.</p>
      </div>} actions={
      <Menu align="end" trigger={props => <IconButton {...props} icon="more" label="More" />}>
        <MenuItem danger icon="trash" onSelect={() => erase(true)}>Erase messages</MenuItem>
      </Menu>} />
    {question}
  </>;
  return <>
    <Ended name={name} ended={ended} onBack={onBack} onRead={() => session.openArchive(at)} onErase={() => erase(true)} />
    {question}
  </>;
}

function Ended({ name, ended, onBack, onRead, onErase }: {
  name: string; ended?: string; onBack?: () => void; onRead: () => void; onErase: () => void;
}) {
  const heading = usePaneFocus();
  usePageTitle(name, 'Ended');
  return (
    <section className="page" aria-label={'Ended conversation with ' + name}>
      <PaneHeader title={name} titleRef={heading} avatar={<Avatar name={name} size={24} />} meta="Ended" onBack={onBack} />
      <div className="request">
        <EmptyState icon="clock" title="This conversation ended" actions={<>
          <Button size="lg" variant="primary" onClick={onRead}>Read messages</Button>
          <Button size="lg" variant="danger" onClick={onErase}>Erase</Button>
        </>}>{ended && 'It ended on ' + ended + '. '}You keep a copy that nobody can write in anymore.</EmptyState>
      </div>
    </section>
  );
}
