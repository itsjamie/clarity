import { Avatar } from '@/components/ui/avatar';
import { EmptyState } from '@/components/ui/empty-state';
import { Select } from '@/components/ui/field';
import { NavRow } from '@/components/ui/nav-row';
import { Spinner } from '@/components/ui/spinner';
import { CommandError } from '@/features/groups/components/command-error';
import { GroupsNeeded } from '@/features/groups/components/groups-needed';
import { notificationModes } from '@/features/groups/components/notification-mode';
import { RowList } from '@/features/groups/components/settings/row-list';
import { useCommand, useGroups } from '@/features/groups/session/groups-context';
import type { GroupChannel, NotificationMode } from '@/generated/protocol';

/** Which conversations may ask for your attention. */
export function NotificationsSection() {
  const { roster, known, nameOf } = useGroups();
  const choices = (group: typeof roster[number]) => group.channels.filter(channel => channel.kind === 'text' && channel.notificationMode);
  const groups = roster.filter(group => !group.direct && choices(group).length > 0);
  const directs = roster.filter(group => group.direct?.state === 'active' && !group.members.some(member => member.blocked) && choices(group).length > 0);
  if (!known) return <GroupsNeeded />;
  if (groups.length === 0 && directs.length === 0) return (
    <EmptyState icon="bell" title="No conversations yet">Choose what each one tells you here, once you’re in a group or a direct message.</EmptyState>
  );
  return <>
    <p className="quiet">What each conversation tells you about. A muted one still counts what you haven’t read.</p>
    {groups.map(group => <RowList key={group.id} title={group.name}>
      {choices(group).map(channel => <Row key={channel.id} groupId={group.id} channel={channel} name={channel.name} />)}
    </RowList>)}
    {directs.length > 0 && <RowList title="Direct messages">
      {directs.flatMap(group => choices(group).map(channel => <Row key={channel.id} direct groupId={group.id} channel={channel} name={nameOf(group.direct!.peer)} />))}
    </RowList>}
  </>;
}

function Row({ groupId, channel, name, direct = false }: { groupId: string; channel: GroupChannel; name: string; direct?: boolean }) {
  const { busy, failure, run } = useCommand();
  return <div className="row-card__item">
    <NavRow label={name} {...direct ? { avatar: <Avatar name={name} size={24} /> } : { icon: 'hash' }} status={<>
      {busy && <Spinner label="Saving" />}
      <Select aria-label={direct ? name : '#' + name} value={channel.notificationMode} onChange={event =>
        void run({ type: 'setNotifications', groupId, channelId: channel.id, mode: event.target.value as NotificationMode })}>
        {notificationModes.map(({ mode, label }) => <option key={mode} value={mode}>{label}</option>)}
      </Select>
    </>} />
    <CommandError failure={failure} />
  </div>;
}
