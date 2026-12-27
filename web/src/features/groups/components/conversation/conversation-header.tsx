import { useEffect, useRef, type ReactNode, type Ref, type RefObject } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Button, IconButton } from '@/components/ui/button';
import { SearchInput } from '@/components/ui/field';
import { Menu, MenuGroup, MenuItem } from '@/components/ui/menu';
import { PaneHeader } from '@/components/ui/pane-header';
import type { GroupChannel, GroupSnapshot } from '@/generated/protocol';
import { touchFirst, usePhone } from '@/hooks/use-media';
import { usePageTitle } from '@/hooks/use-page-title';
import { isComposing } from '@/utils/composition';
import { searchTerm, wantedRead, type ChannelState, type Conversation } from '../../session/channel-machine';
import type { CommandView } from '../../session/command-control';
import { useGroups, useGroupsSession } from '../../session/groups-context';
import type { LocalCommand } from '../../session/groups-machine';
import { usePeerPresence } from '../../session/peer-presence';
import { notificationModes } from '../notification-mode';

interface ConversationHeaderProps {
  group: GroupSnapshot;
  channel: GroupChannel;
  at: Conversation;
  chat: ChannelState;
  titleRef: Ref<HTMLHeadingElement>;
  /** The message box. */
  writer: RefObject<HTMLElement | null>;
  onBack?: () => void;
  beside: boolean;
  notifications: CommandView & { run: (command: LocalCommand) => Promise<boolean> };
  search: Search;
  /** Buttons after the search and the notifications. */
  children?: ReactNode;
}

/** The words in the search field. Without any text the field is not there. */
export interface Search {
  typed?: string;
  type: (text: string) => void;
  /** Puts the field away and shows the conversation again. */
  close: () => void;
}

const presenceWord = { online: 'Online', offline: 'Offline', none: undefined } as const;

/** Where you are, and what you can do with the whole conversation. The sidebar
 * names the group of a channel. A phone shows no sidebar here. */
export function ConversationHeader({ group, channel, at, chat, titleRef, writer, onBack, beside, notifications, search: { typed, type, close }, children }: ConversationHeaderProps) {
  const session = useGroupsSession();
  const { nameOf, connection } = useGroups();
  const phone = usePhone();
  const { direct } = group;
  const archived = direct?.state === 'archived';
  const name = direct ? nameOf(direct.peer) : channel.name;
  usePageTitle(...(beside ? [] : archived ? [name, 'Ended'] : direct ? [name] : ['#' + name, group.name]));
  const presenceOf = usePeerPresence();
  const presence = direct?.state === 'active' ? presenceOf(direct.peer) : 'none';

  const field = useRef<HTMLInputElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  /** Where someone goes on after the search. */
  const before = useRef<Element | null>(null);
  const searching = typed !== undefined;
  const leave = () => {
    close();
    requestAnimationFrame(() => (before.current?.isConnected ? before.current as HTMLElement : opener.current)?.focus());
  };
  useEffect(() => {
    const open = (event: KeyboardEvent) => {
      // A second press belongs to the browser's own search.
      if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey || event.key.toLowerCase() !== 'f' ||
          event.defaultPrevented || isComposing(event) || document.activeElement === field.current ||
          document.activeElement?.closest('dialog, [popover]')) return;
      event.preventDefault();
      if (!field.current) {
        before.current = document.activeElement === document.body ? writer.current : document.activeElement;
        type('');
      }
      requestAnimationFrame(() => field.current?.focus());
    };
    window.addEventListener('keydown', open);
    return () => window.removeEventListener('keydown', open);
  }, [type, writer]);

  const mode = notificationModes.find(item => item.mode === channel.notificationMode);
  // Earlier messages show it where they come in.
  const pending = wantedRead(chat);
  const query = searchTerm(typed ?? '');
  const busy = connection.kind === 'online' && pending && pending.before === undefined;
  const finding = busy && pending.type === 'searchMessages' && pending.query === query;
  return (
    <PaneHeader title={name} level={beside ? 2 : 1} titleRef={titleRef} onBack={onBack} busy={chat.kind === 'page' && busy && !finding}
      {...(direct ? { avatar: <Avatar name={name} size={24} presence={presence} /> } : { icon: 'hash' })}
      meta={archived ? 'Ended' : direct ? presenceWord[presence] : phone && !beside && <bdi>{group.name}</bdi>}>
      {searching ? <form className="conversation__search" role="search" onSubmit={event => {
        event.preventDefault();
        if (query && !finding) session.turn({ type: 'searchMessages', groupId: at.groupId, channelId: at.channelId, query });
      }} onKeyDown={event => {
        if (event.key !== 'Escape' || isComposing(event.nativeEvent)) return;
        event.stopPropagation();
        leave();
      }}>
        <SearchInput ref={field} autoFocus={typed === ''} label="Search messages" placeholder="Words or phrase" maxLength={128} value={typed} onChange={type} onClose={leave} />
        <Button type="submit" disabled={!query} busy={finding}>Search</Button>
      </form> : <>
        <IconButton ref={opener} icon="search" label="Search messages" shortcut="Ctrl F" onClick={event => {
          // The keyboard comes back to this button. On a touch screen the message box would open another one.
          before.current = event.detail === 0 || touchFirst() ? null : writer.current;
          type('');
        }} />
        {mode && !archived && <Menu align="end" trigger={props => <IconButton {...props} icon={mode.icon} label="Notifications" busy={notifications.busy} />}>
          <MenuGroup exclusive label={'Notifications from ' + (direct ? name : '#' + name)}>
            {notificationModes.map(item => <MenuItem key={item.mode} icon={item.icon} checked={item === mode}
              onSelect={() => void notifications.run({ type: 'setNotifications', groupId: at.groupId, channelId: at.channelId, mode: item.mode })}>{item.label}</MenuItem>)}
          </MenuGroup>
        </Menu>}
        {children}
      </>}
    </PaneHeader>
  );
}
