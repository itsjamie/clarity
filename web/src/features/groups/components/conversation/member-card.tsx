import { useState, type ComponentProps } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { CopyButton } from '@/components/ui/copy-button';
import { NavRow } from '@/components/ui/nav-row';
import { Icon } from '@/components/ui/icon';
import { Popover } from '@/components/ui/popover';
import { StatusIcon } from '@/components/ui/status-icon';
import { Switch } from '@/components/ui/switch';
import type { GroupMember, GroupSnapshot } from '@/generated/protocol';
import { useSessionState } from '@/hooks/use-session-state';
import { contactsStore } from '@/lib/presence/presence-service';
import { useCommand, useGroups } from '../../session/groups-context';
import { useMemberPresence } from '../../session/peer-presence';
import { roleNames } from '../../session/permissions';
import { directLabel, useDirect } from '../../session/use-direct';
import { useMember } from '../../session/use-members';
import { looksOffline, showMe, showMeLabel, showsMe } from '../../visibility';
import type { CallPerson } from '../call/call-people';
import { OwnShareCard } from '../call/own-share';
import { PersonSound } from '../call/person-sound';
import { PersonState } from '../call/person-state';
import { CommandError } from '../command-error';
import { MemberActions } from '../settings/member-actions';
import { MemberRole } from '../settings/member-role';

type Actions = Parameters<ComponentProps<typeof MemberActions>['children']>[0];

/** A member in the list. In your own call they are also a `person` who talks or
 * is muted. */
export function MemberCard({ group, member, person }: { group: GroupSnapshot; member: GroupMember; person?: CallPerson }) {
  const { code: you, nameOf } = useGroups();
  const { code, role } = member;
  const name = nameOf(code);
  const presence = useMemberPresence()(member);
  return <PersonCard group={group} code={code} side="left" trigger={props =>
    <NavRow popup={props} label={name} note={code === you ? '(you)' : undefined} dimmed={presence === 'offline'}
      avatar={<Avatar name={name} size={24} presence={presence} speaking={person?.speaking} />}
      status={<>{person && <PersonState person={person} />}
        {code === you && looksOffline(group, member) && <StatusIcon icon="eye-off" label="Others see you as offline" />}<MemberRole role={role} /></>} />} />;
}

/** The card of someone, which opens from wherever they stand: the list, a voice
 * channel or the call. */
export function PersonCard({ group, code, ...popover }: { group: GroupSnapshot | undefined; code: string }
  & Pick<ComponentProps<typeof Popover>, 'trigger' | 'side' | 'align' | 'contextFor'>) {
  const { nameOf } = useGroups();
  const member = group?.members.find(item => item.code === code);
  const name = nameOf(code);
  // Somebody can still be in the call for a moment after they left the group.
  if (!group || !member) return <Popover {...popover} label={name} width={296}>
    {close => <div className="profile"><h2><bdi>{name}</bdi></h2><PersonSound code={code} close={close} /></div>}
  </Popover>;
  return <MemberActions group={group} member={member}>{actions =>
    <Popover {...popover} label={name} width={296}>
      {close => <MemberDetails group={group} member={member} actions={actions} close={close} />}
    </Popover>}
  </MemberActions>;
}

/** What the card of a member holds: who they are, in your call what you hear of
 * them, and everything you can do with them. */
export function MemberDetails({ group, member, actions, close }: {
  group: GroupSnapshot; member: GroupMember; actions: Actions; close: () => void;
}) {
  const { code: you } = useGroups();
  return <div className="profile">
    <Profile group={group} member={member} />
    {member.code === you ? <><OwnShareCard /><ShowMe group={group} hidden={looksOffline(group, member)} /></>
      : <PersonSound code={member.code} close={close} />}
    {actions.length > 0 && <div className="profile__actions">
      {actions.map(({ id, label, icon, danger, run }) => <Button key={id} full size="sm" icon={icon} variant={danger ? 'danger' : 'ghost'} onClick={() => {
        close();
        run();
      }}>{label}</Button>)}
    </div>}
  </div>;
}

/** The question that the page for new groups asked, on your own card. */
function ShowMe({ group, hidden }: { group: GroupSnapshot; hidden: boolean }) {
  const { busy, failure, retry, run } = useCommand();
  return <>
    <Switch label={showMeLabel} description={hidden && 'Others see you as offline.'} checked={showsMe(group)} busy={busy}
      onChange={visible => void run(showMe(group.id, visible))} />
    <CommandError failure={failure} retry={retry} />
  </>;
}

function Profile({ group, member: listed }: { group: GroupSnapshot; member: GroupMember }) {
  const { code: you, nameOf, sharedName } = useGroups();
  const member = useMember(group, listed);
  const { code, role, blocked, voiceChannelId } = member;
  const presence = useMemberPresence()(member);
  const { contacts } = useSessionState(contactsStore);
  const { state, open, busy, failure } = useDirect(code);
  const [problem, setProblem] = useState<string>();
  const name = nameOf(code);
  const shared = sharedName(code);
  const friend = contacts.some(contact => contact.code === code);
  const channel = presence === 'online' ? group.channels.find(item => item.id === voiceChannelId) : undefined;
  const add = () => {
    try {
      contactsStore.add(code, '', you);
    } catch (error) {
      setProblem(error instanceof Error ? error.message : 'This friend couldn’t be added.');
    }
  };
  return <>
    <div className="profile__head">
      <Avatar name={name} size={56} presence={presence} />
      <div>
        <h2><bdi>{name}</bdi></h2>
        <p className="quiet">{blocked ? 'Blocked' : <>{roleNames[role]} of <bdi>{group.name}</bdi></>}</p>
        {channel && <p className="profile__call"><Icon name="speaker" size={14} /> In <bdi>{channel.name}</bdi></p>}
      </div>
    </div>
    {shared && shared !== name && <p className="quiet">They call themselves <bdi>{shared}</bdi>.</p>}
    <CopyButton look="text" value={code} label="Copy friend code">{code} <Icon name="copy" size={14} /></CopyButton>
    {code !== you && !blocked && <div className="actions">
      {open && <Button size="sm" variant="primary" icon="chat" busy={busy} onClick={open}>{directLabel(state)}</Button>}
      {friend ? <span className="quiet">In your friends</span> : <Button size="sm" icon="person-add" onClick={add}>Add friend</Button>}
    </div>}
    {open && !state && !blocked && <p className="quiet">You can write once both of you agree.</p>}
    {(failure ?? problem) && <p className="profile__failure" role="alert">{failure ?? problem}</p>}
  </>;
}
