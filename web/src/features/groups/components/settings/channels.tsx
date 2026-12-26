import { useRef, useState } from 'react';
import type { IconName } from '@/components/ui/icon';
import { MenuItem, MenuSeparator } from '@/components/ui/menu';
import { NavRow } from '@/components/ui/nav-row';
import type { GroupChannel, GroupSnapshot } from '@/generated/protocol';
import { ConfirmCommand } from '../confirm-command';
import { NameRow } from './name-row';
import { RowList } from './row-list';

const kinds = [
  { kind: 'text', title: 'Text channels', add: 'New text channel', icon: 'hash' },
  { kind: 'voice', title: 'Voice channels', add: 'New voice channel', icon: 'speaker' },
] as const;

/** Every channel, and a line below each kind to add more of them. */
export function Channels({ group }: { group: GroupSnapshot }) {
  return <>
    <p className="quiet">Everyone in the group can open every channel.</p>
    {kinds.map(({ kind, title, add, icon }) => (
      <RowList key={kind} title={title}
        note={kind === 'voice' && !group.voiceEnabled && 'Calls aren’t available on this server, so nobody can join these yet.'}>
        {group.channels.filter(channel => channel.kind === kind).map(channel => <Channel key={channel.id} group={group} channel={channel} icon={icon} />)}
        <NameRow icon="plus" label={add} action="Add" command={name => ({ type: 'createChannel', groupId: group.id, name, kind })} />
      </RowList>
    ))}
  </>;
}

function Channel({ group, channel, icon }: { group: GroupSnapshot; channel: GroupChannel; icon: IconName }) {
  const row = useRef<HTMLDivElement>(null);
  const [asked, ask] = useState<'rename' | 'delete'>();
  const { id: channelId, name, kind } = channel;
  const target = { groupId: group.id, channelId };
  const renamed = () => {
    ask(undefined);
    // The field goes, so the keyboard returns to what opened it.
    requestAnimationFrame(() => row.current?.querySelector('button')?.focus());
  };
  return (
    <div className="row-card__item" ref={row}>
      {asked === 'rename' ? <NameRow icon={icon} label="Channel name" action="Save" name={name} onClose={renamed}
        command={next => ({ type: 'renameChannel', ...target, name: next })} />
        : <NavRow icon={icon} label={name} menu={<>
          <MenuItem icon="pencil" onSelect={() => ask('rename')}>Rename</MenuItem>
          <MenuSeparator />
          <MenuItem danger icon="trash" onSelect={() => ask('delete')}>Delete channel</MenuItem>
        </>} />}
      {asked === 'delete' && <ConfirmCommand title={'Delete ' + (kind === 'text' ? '#' : '') + name + '?'} confirm="Delete channel"
        command={{ type: 'deleteChannel', ...target }} onClose={() => ask(undefined)}
        body={kind === 'text' ? 'Everyone loses its messages and files. This can’t be undone.' : 'A call in it ends for everyone. This can’t be undone.'} />}
    </div>
  );
}
