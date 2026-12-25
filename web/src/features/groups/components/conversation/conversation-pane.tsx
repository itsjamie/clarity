import { useCallback, useContext, useRef, useState, type ReactNode } from 'react';
import { Banner } from '@/components/ui/banner';
import { Button, IconButton } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { TextArea } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { Menu, MenuItem } from '@/components/ui/menu';
import { Skeleton } from '@/components/ui/spinner';
import type { ChannelMessage, GroupChannel, GroupSnapshot } from '@/generated/protocol';
import { useInviteCopy } from '@/hooks/use-invite-copy';
import { touchFirst, usePhone, useWide } from '@/hooks/use-media';
import { usePaneFocus } from '@/hooks/use-pane-focus';
import type { ChannelState, Conversation } from '../../session/channel-machine';
import { canEdit, type Editor } from '../../session/drafts-machine';
import { explain } from '../../session/errors';
import { replaceable } from '../../session/file-machine';
import { MembersBeside, useCommand, useConversation, useGroups, useGroupsSession } from '../../session/groups-context';
import { CommandError } from '../command-error';
import { GifPass } from '../gifs/gif-pass';
import { Composer } from './composer';
import { ConversationHeader } from './conversation-header';
import { History, type EditControls } from './history';
import { MembersPanel, membersPanel } from './members-panel';
import { useFileDrop } from './use-file-drop';

interface ConversationPaneProps {
  group: GroupSnapshot;
  channel: GroupChannel;
  onBack?: () => void;
  /** Stands next to a call, which keeps the title, the focus and the members. */
  beside?: boolean;
  /** More buttons for the header. */
  actions?: ReactNode;
  /** Stands where the message box was, once nobody can write anymore. */
  ending?: ReactNode;
}

/** A channel or a direct message. Give it the key of its conversation, so
 * another one starts afresh. */
export function ConversationPane({ group, channel, onBack, beside = false, actions, ending }: ConversationPaneProps) {
  const session = useGroupsSession();
  const { nameOf, go } = useGroups();
  const { at, chat, draft } = useConversation({ groupId: group.id, channelId: channel.id });
  const notifications = useCommand();
  const marking = useCommand();
  const writer = useRef<HTMLElement>(null);
  const edits = useRef<EditControls>(null);
  const heading = usePaneFocus(beside);
  const phone = usePhone();
  const wide = useWide();
  const [docked, dock] = useContext(MembersBeside);
  const [over, setOver] = useState(false);
  const closeMembers = useCallback(() => setOver(false), []);
  const { direct } = group;
  const archived = direct?.state === 'archived';
  const members = !direct && !beside && (wide ? docked : over);
  const showMembers = wide ? dock : setOver;
  const read = chat.kind === 'page' && chat.read.kind !== 'none' ? chat.read.command : undefined;
  const [startShown, showStart] = useState(false);

  // A search that is still on screen keeps its field, also after a look around.
  const found = chat.kind !== 'closed' && chat.query.type === 'searchMessages' ? chat.query.query : undefined;
  const [typed, type] = useState(found);
  // Writing something leads back to the conversation, and the field goes too.
  const [results, showResults] = useState(found);
  if (results !== found) {
    showResults(found);
    if (found === undefined) type(undefined);
  }
  const leaveSearch = useCallback(() => {
    type(undefined);
    session.turn({ type: 'history', groupId: at.groupId, channelId: at.channelId });
  }, [at, session]);
  const searches = found !== undefined || (chat.kind === 'page' && chat.next.kind !== 'none' && chat.next.query.type === 'searchMessages');
  const search = { typed, type, close: searches ? leaveSearch : () => type(undefined) };

  const { run: mark } = marking;
  const markRead = useCallback((command: Parameters<typeof mark>[0]) => void mark(command), [mark]);
  const reply = useCallback((original: ChannelMessage) => {
    session.draft(at, { kind: 'reply', choice: { kind: 'replying', original } });
    writer.current?.focus();
  }, [at, session]);
  const goOn = useCallback(() => { if (!touchFirst()) writer.current?.focus(); }, []);
  const { over: dropping, target } = useFileDrop(archived || !replaceable(draft.file) ? undefined : file => {
    session.choose(at, file);
    writer.current?.focus();
  });
  return (
    <section className="conversation"
      aria-label={direct ? (archived ? 'Archived messages with ' : 'Messages with ') + nameOf(direct.peer) : 'Messages in ' + channel.name}>
      <ConversationHeader group={group} channel={channel} at={at} chat={chat} titleRef={heading} writer={writer} onBack={onBack} beside={beside} notifications={notifications} search={search}>
        {!direct && !beside && <>
          <IconButton icon="people" label="Members" pressed={members} aria-controls={membersPanel} onClick={() => showMembers(!members)} />
          <Menu align="end" trigger={props => <IconButton {...props} icon="more" label="More" />}>
            <MenuItem icon="check" disabled={!read} onSelect={() => { if (read) void marking.run(read); }}>Mark as read</MenuItem>
            <MenuItem icon="settings" onSelect={() => go({ kind: 'group-settings', groupId: group.id, section: 'overview' }, { list: phone })}>Group settings</MenuItem>
          </Menu>
        </>}
        {actions}
      </ConversationHeader>
      <CommandError failure={notifications.failure && 'The notifications didn’t change. ' + notifications.failure} retry={notifications.retry} />
      <CommandError failure={marking.failure && 'Not marked as read. ' + marking.failure} retry={marking.retry} />
      <div className="conversation__columns">
        <div className="conversation__main" {...target}>
          {chat.kind === 'page' ? <GifPass.Provider value={group.gifs}>
            <History group={group} channel={channel} at={at} chat={chat} outbox={draft.outbox} uploading={draft.file.kind === 'sending'} editor={draft.editor} edits={edits}
              onMarkRead={markRead} onReply={reply} onWrite={goOn} onLeaveSearch={leaveSearch} onStart={showStart} />
          </GifPass.Provider> : <NoPage chat={chat} />}
          <EditElsewhere at={at} chat={chat} editor={draft.editor} onResume={() => edits.current?.resume()} onDiscard={goOn} />
          {archived ? ending : <Composer group={group} channel={channel} at={at} chat={chat} draft={draft} writer={writer} quiet={beside} startShown={startShown} onUp={() => edits.current?.last()} />}
          {dropping > 0 && <div className="conversation__drop" aria-hidden="true">
            <Icon name="attach" size={24} /> {dropping > 1 ? 'A message takes one file. Drop to attach the first.' : 'Drop a file to attach it'}
          </div>}
        </div>
        {members && <MembersPanel group={group} onClose={wide ? undefined : closeMembers} />}
      </div>
    </section>
  );
}

/** What stands in place of messages that are not here yet. */
function NoPage({ chat }: { chat: Exclude<ReturnType<typeof useConversation>['chat'], { kind: 'page' }> }) {
  const session = useGroupsSession();
  const { connection } = useGroups();
  if (chat.kind === 'failed') return (
    <div className="conversation__state" role="alert">
      <EmptyState icon="warning" title="The messages didn’t load" actions={<Button size="lg" variant="primary" onClick={session.retryRead}>Try again</Button>}>
        {explain(chat.query, { kind: 'refused', error: chat.error })}
      </EmptyState>
    </div>
  );
  return connection.kind === 'online' || connection.kind === 'connecting'
    ? <div className="conversation__state"><Skeleton rows={6} avatar={36} label="Loading messages" /></div>
    : <div className="conversation__state"><EmptyState icon="signal" title="You’re offline">Messages will load when you reconnect.</EmptyState></div>;
}

interface EditElsewhereProps {
  at: Conversation;
  chat: ChannelState;
  editor: Editor;
  onResume: () => void;
  onDiscard: () => void;
}

/** An edit that someone cannot see where its message was: the way back to it,
 * or the text of one that can no longer be saved. */
function EditElsewhere({ at, chat, editor, onResume, onDiscard }: EditElsewhereProps) {
  const session = useGroupsSession();
  const { copy, write } = useInviteCopy();
  if (editor.kind === 'editing' && !canEdit(editor) && chat.kind === 'page' && !chat.page.messages.some(({ id }) => id === editor.original.id)) {
    return <div className="conversation__edit">
      <Banner tone="info" action={<Button size="sm" onClick={onResume}>Continue editing</Button>}>You’re still editing a message.</Banner>
    </div>;
  }
  if (editor.kind !== 'retired') return null;
  return <div className="conversation__edit">
    <Banner tone="warning">The message you were editing was changed or deleted. Your edit wasn’t saved.</Banner>
    <TextArea aria-label="Unsaved edit" readOnly value={editor.typed} rows={2} />
    <div className="actions">
      <Button size="sm" onClick={() => void write(editor.typed)}>{copy.kind === 'copied' ? 'Copied' : 'Copy text'}</Button>
      <Button size="sm" variant="ghost" onClick={() => {
        session.draft(at, { kind: 'editor', event: { kind: 'cancel' } });
        onDiscard();
      }}>Discard</Button>
    </div>
  </div>;
}
