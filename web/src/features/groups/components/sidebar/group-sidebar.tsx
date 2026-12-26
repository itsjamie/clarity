import { useState } from 'react';
import { useLocation } from 'react-router-dom';
import type { ChannelKind, GroupChannel, GroupSnapshot } from '@/generated/protocol';
import { Avatar } from '@/components/ui/avatar';
import { Button, IconButton } from '@/components/ui/button';
import { Menu, MenuItem, MenuSeparator } from '@/components/ui/menu';
import { NavRow, NavSection } from '@/components/ui/nav-row';
import { usePhone } from '@/hooks/use-media';
import { inPlace } from '../../calls';
import { inCall } from '../../session/call-state';
import { sameConversation } from '../../session/channel-machine';
import { useCallMedia, useCallStatus, useCommand, useEnterCall, useGroups } from '../../session/groups-context';
import { useLive } from '../../session/live-context';
import { canManage, isOwner } from '../../session/permissions';
import { samePlace } from '../../session/place-machine';
import { showMe, showMeLabel, showsMe } from '../../visibility';
import { callPeople } from '../call/call-people';
import { PersonState } from '../call/person-state';
import { CommandError } from '../command-error';
import { PersonCard } from '../conversation/member-card';
import { ConversationRow } from '../conversation-row';
import { ChannelDialog } from '../settings/channel-dialog';
import { InviteDialog } from '../settings/invite-people';
import { LeaveGroup } from '../settings/leave-group';

/** The channels of one group, and what someone can do with the group. */
export function GroupSidebar({ group }: { group: GroupSnapshot }) {
  const { code } = useGroups();
  const [adding, add] = useState<ChannelKind>();
  const manager = canManage(group, code);
  // While a kind of channel is missing, adding the first one takes its place.
  const section = (kind: ChannelKind) => {
    const channels = group.channels.filter(channel => channel.kind === kind);
    const empty = channels.length === 0;
    const label = 'Add a ' + kind + ' channel';
    return {
      channels,
      offer: empty && manager && <NavRow dimmed icon="plus" label={label} onClick={() => add(kind)} />,
      action: !empty && manager && <IconButton icon="plus" size="sm" label={label} onClick={() => add(kind)} />,
      note: empty && !manager && 'No ' + kind + ' channels yet.',
    };
  };
  const [text, voice] = [section('text'), section('voice')];
  return (
    <nav className="sidebar" aria-label={group.name}>
      <GroupMenu group={group} />
      <NavSection title="Text channels" action={text.action} note={text.note}>
        {text.offer}
        {text.channels.map(channel => <TextRow key={channel.id} group={group} channel={channel} />)}
      </NavSection>
      <NavSection title="Voice channels" action={voice.action} note={group.voiceEnabled ? voice.note : 'Calls aren’t available on this server.'}>
        {voice.offer}
        {voice.channels.map(channel => <VoiceRow key={channel.id} group={group} channel={channel} />)}
      </NavSection>
      {adding && <ChannelDialog group={group} kind={adding} onClose={() => add(undefined)} />}
    </nav>
  );
}

function GroupMenu({ group }: { group: GroupSnapshot }) {
  const { code, go } = useGroups();
  const phone = usePhone();
  const { run, failure, retry } = useCommand();
  const [open, setOpen] = useState<'invite' | 'leave'>();
  const close = () => setOpen(undefined);
  const groupId = group.id;
  return (
    <div className="sidebar__head">
      <h2 className="sidebar__title">
        <Menu trigger={props => <Button {...props} variant="ghost" iconEnd="chevron-down" full>{group.name}</Button>}>
          {canManage(group, code) && <MenuItem icon="person-add" onSelect={() => setOpen('invite')}>Invite people</MenuItem>}
          <MenuItem icon="settings" onSelect={() => go({ kind: 'group-settings', groupId, section: 'overview' }, { list: phone })}>Group settings</MenuItem>
          <MenuItem icon="eye" checked={showsMe(group)} onSelect={() => void run(showMe(groupId, !showsMe(group)))}>{showMeLabel}</MenuItem>
          {!isOwner(group, code) && <>
            <MenuSeparator />
            <MenuItem danger icon="leave" onSelect={() => setOpen('leave')}>Leave group</MenuItem>
          </>}
        </Menu>
      </h2>
      <CommandError failure={failure} retry={retry} />
      {open === 'invite' && <InviteDialog group={group} onClose={close} />}
      {open === 'leave' && <LeaveGroup group={group} onClose={close} />}
    </div>
  );
}

function TextRow({ group, channel }: { group: GroupSnapshot; channel: GroupChannel }) {
  const { place, go } = useGroups();
  const { pathname } = useLocation();
  const target = { kind: 'conversation', groupId: group.id, channelId: channel.id } as const;
  return <ConversationRow channel={channel} label={channel.name} icon="hash" selected={pathname === '/groups' && samePlace(place, target)}
    onClick={() => go(target)} />;
}

/** A voice channel and the people in it. Only the joined one follows the media,
 * and it is green while the sound flows. Others show whom the server says agreed
 * to be seen, and nobody once the server says nothing. */
function VoiceRow({ group, channel }: { group: GroupSnapshot; channel: GroupChannel }) {
  const { call, again, code, place, nameOf } = useGroups();
  const status = useCallStatus();
  const told = !!useLive().roster;
  const enterCall = useEnterCall();
  const { pathname } = useLocation();
  const target = { groupId: group.id, channelId: channel.id };
  const joined = inCall(call, target);
  // The page of a call that was lost stays, to say why.
  const shown = joined || sameConversation(again, target);
  return <>
    <NavRow label={channel.name} icon="speaker" dimmed={!group.voiceEnabled} live={joined && status === 'Connected'}
      status={joined && <span className="sr-only">Your call</span>}
      selected={shown && pathname === '/groups' && place.kind === 'call'}
      onClick={group.voiceEnabled ? () => enterCall(target) : undefined} />
    {joined && call.kind === 'connected' ? <JoinedPeople group={group} /> : (joined || told) && peopleIn(group, channel, code).map(member =>
      <PersonCard key={member.code} group={group} code={member.code} side="right" trigger={props =>
        <NavRow popup={props} indent avatar={<Avatar name={nameOf(member.code)} size={20} />}
          label={nameOf(member.code)} note={member.code === code ? '(you)' : undefined} />} />)}
  </>;
}

function peopleIn(group: GroupSnapshot, channel: GroupChannel, you: string) {
  const people = group.members.filter(member => member.online && !member.blocked && member.voiceChannelId === channel.id);
  return inPlace(people, member => member.code, group, you);
}

function JoinedPeople({ group }: { group: GroupSnapshot }) {
  const { code, nameOf } = useGroups();
  const media = useCallMedia();
  if (media?.snapshot.kind !== 'connected') return null;
  return inPlace(callPeople(media.snapshot), person => person.name, group, code).map(person =>
    <PersonCard key={person.identity} group={group} code={person.name} side="right" trigger={props =>
      <NavRow popup={props} indent avatar={<Avatar name={nameOf(person.name)} size={20} speaking={person.speaking} />}
        label={nameOf(person.name)} note={person.local ? '(you)' : undefined}
        status={<PersonState person={person} />} />} />);
}
