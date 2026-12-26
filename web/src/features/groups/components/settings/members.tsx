import { Fragment } from 'react';
import { MenuItem, MenuSeparator } from '@/components/ui/menu';
import type { GroupRole, GroupSnapshot } from '@/generated/protocol';
import { useGroups } from '../../session/groups-context';
import { useMemberPresence } from '../../session/peer-presence';
import { roleNames } from '../../session/permissions';
import { MemberActions } from './member-actions';
import { PeopleList, PersonRow } from './people-list';
import { usePeopleByName } from './use-people-by-name';

const ranks: Record<GroupRole, number> = { owner: 0, moderator: 1, member: 2 };

/** Whoever looks after the group first, then everyone else, by name. */
export function Members({ group }: { group: GroupSnapshot }) {
  const { code: you } = useGroups();
  const byName = usePeopleByName();
  const presenceOf = useMemberPresence();
  const people = [...group.members].sort((a, b) => ranks[a.role] - ranks[b.role] || byName(a.code, b.code));
  return <>
    <p className="quiet">Moderators invite, remove and ban people, and change channels.</p>
    <PeopleList of="members" people={people}>{member =>
      <MemberActions group={group} member={member}>{actions =>
        <PersonRow code={member.code} presence={presenceOf(member)} note={member.code === you ? '(you)' : undefined}
          state={member.blocked ? 'Blocked' : undefined} end={<span className="person__role">{member.role !== 'member' && roleNames[member.role]}</span>}
          menu={actions.length > 0 ? actions.map(({ id, label, icon, danger, run }, index) => <Fragment key={id}>
            {danger && index > 0 && !actions[index - 1]!.danger && <MenuSeparator />}
            <MenuItem icon={icon} danger={danger} onSelect={run}>{label}</MenuItem>
          </Fragment>) : null} />}
      </MemberActions>}</PeopleList>
  </>;
}
