import { useState, type ReactNode } from 'react';
import type { GroupMember, GroupSnapshot } from '@/generated/protocol';
import { memberActions, type MemberAction, type MemberActionId } from '../../member-actions';
import { useGroups } from '../../session/groups-context';
import type { LocalCommand } from '../../session/groups-machine';
import { ConfirmCommand } from '../confirm-command';
import { BlockPerson } from './block-person';
import { giveGroupBody } from './give-group';

interface Question { title: string; body: string; confirm: string; danger?: boolean; command: LocalCommand }

/** Everything this account may do with a member. Children draw the controls,
 * in a menu or in a card. Each of them asks first. */
export function MemberActions({ group, member, children }: {
  group: GroupSnapshot; member: GroupMember; children: (actions: (MemberAction & { run: () => void })[]) => ReactNode;
}) {
  const { code: you, nameOf } = useGroups();
  const [asked, ask] = useState<MemberActionId>();
  const name = nameOf(member.code);
  const target = { groupId: group.id, code: member.code };
  const questions: Record<Exclude<MemberActionId, 'block'>, Question> = {
    promote: { title: 'Make ' + name + ' a moderator?', confirm: 'Make moderator', danger: false, command: { type: 'setRole', ...target, role: 'moderator' },
      body: 'Moderators invite, remove and ban people, and change channels.' },
    demote: { title: 'Remove ' + name + ' as moderator?', confirm: 'Remove moderator', command: { type: 'setRole', ...target, role: 'member' },
      body: 'They stay in the group as a member. Invitations they made stop working.' },
    transfer: { title: 'Give ' + group.name + ' to ' + name + '?', confirm: 'Give ownership', command: { type: 'transfer', ...target }, body: giveGroupBody },
    kick: { title: 'Remove ' + name + '?', confirm: 'Remove ' + name, command: { type: 'kick', ...target },
      body: 'They lose access to ' + group.name + ' now, and need a new invitation to come back.' },
    ban: { title: 'Ban ' + name + '?', confirm: 'Ban ' + name, command: { type: 'ban', ...target },
      body: 'They lose access to ' + group.name + ' now and can’t come back, even with an invitation.' },
    unblock: { title: 'Unblock ' + name + '?', confirm: 'Unblock', danger: false, command: { type: 'unblock', code: member.code },
      body: 'They can message you and see when you’re online again.' },
  };
  return <>
    {children(memberActions(group, you, member).map(action => ({ ...action, run: () => ask(action.id) })))}
    {asked === 'block' ? <BlockPerson code={member.code} onClose={() => ask(undefined)} />
      : asked && <ConfirmCommand {...questions[asked]} onClose={() => ask(undefined)} />}
  </>;
}
