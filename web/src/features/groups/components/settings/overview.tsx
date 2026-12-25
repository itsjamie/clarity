import { useState } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import type { GroupSnapshot } from '@/generated/protocol';
import { callTarget } from '../../session/call-state';
import { useGroups } from '../../session/groups-context';
import { isOwner } from '../../session/permissions';
import { ConfirmCommand } from '../confirm-command';
import { EditName } from './edit-name';
import { GiveGroup } from './give-group';
import { LeaveGroup } from './leave-group';
import { Visibility } from './visibility';

/** The name of a group, what it sees of you, and the way out of it. */
export function Overview({ group }: { group: GroupSnapshot }) {
  const { code, nameOf } = useGroups();
  const owner = group.members.find(member => member.role === 'owner');
  const picture = <Avatar name={group.name} size={40} />;
  return <>
    <SettingsGroup>
      {isOwner(group, code) ? <EditName leading={picture} label="Group name" name={group.name} command={name => ({ type: 'rename', groupId: group.id, name })} />
        : <SettingsRow leading={picture} title={<bdi>{group.name}</bdi>} description={owner && <><bdi>{nameOf(owner.code)}</bdi> owns this group.</>} />}
      {!group.voiceEnabled && <SettingsRow leading={<Icon name="speaker-off" />} title="Calls aren’t available" description="Whoever runs the server can turn them on." />}
    </SettingsGroup>
    <SettingsGroup title="What others see" description="This device only. Blocked people never see you.">
      <Visibility group={group} />
    </SettingsGroup>
    {isOwner(group, code) ? <Ownership group={group} /> : <Membership group={group} />}
  </>;
}

function Membership({ group }: { group: GroupSnapshot }) {
  const [leaving, leave] = useState(false);
  return <>
    <SettingsGroup>
      <SettingsRow title="Leave this group" description="You lose its channels, and need a new invitation to come back.">
        <Button variant="danger" onClick={() => leave(true)}>Leave group</Button>
      </SettingsRow>
    </SettingsGroup>
    {leaving && <LeaveGroup group={group} onClose={() => leave(false)} />}
  </>;
}

/** Owners cannot leave. They give the group to someone else first, or delete it. */
function Ownership({ group }: { group: GroupSnapshot }) {
  const [asked, ask] = useState<'give' | 'delete'>();
  const close = () => ask(undefined);
  const count = group.members.length;
  const inCall = callTarget(useGroups().call)?.groupId === group.id;
  return <>
    <SettingsGroup>
      <SettingsRow title="Give the group away" description={'Owners can’t leave. ' + (count > 1 ? 'Give the group to someone else first.' : 'Invite someone who can take it over.')}>
        {count > 1 && <Button onClick={() => ask('give')}>Choose a member</Button>}
      </SettingsRow>
      <SettingsRow title="Delete this group" description="Its channels, messages and files are gone for everyone.">
        <Button variant="danger" onClick={() => ask('delete')}>Delete group</Button>
      </SettingsRow>
    </SettingsGroup>
    {asked === 'give' && <GiveGroup group={group} onClose={close} />}
    {asked === 'delete' && <ConfirmCommand title={'Delete ' + group.name + '?'} confirm="Delete group" command={{ type: 'delete', groupId: group.id }}
      body={(inCall ? 'Your call ends. ' : '') + (count > 1 ? 'All ' + count + ' members lose' : 'You lose') + ' its channels, messages and files. This can’t be undone.'} onClose={close} />}
  </>;
}
