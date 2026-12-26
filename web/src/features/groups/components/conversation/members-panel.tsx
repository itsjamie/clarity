import { memo, useEffect, useRef } from 'react';
import { IconButton } from '@/components/ui/button';
import { NavSection } from '@/components/ui/nav-row';
import type { GroupChannel, GroupMember, GroupSnapshot } from '@/generated/protocol';
import { inCall } from '../../session/call-state';
import { useCallMedia, useGroups } from '../../session/groups-context';
import { useMembers } from '../../session/use-members';
import { callPeople } from '../call/call-people';
import { MemberCard } from './member-card';

/** What opens the panel names it in `aria-controls`. */
export const membersPanel = 'members-panel';
const opener = '[aria-controls="' + membersPanel + '"]';

/** Who is in the group, first the people who talk. With a way to close it, it
 * lies over the messages and goes with a press elsewhere. Typing next to it
 * draws none of it again. */
export const MembersPanel = memo(function MembersPanel({ group, onClose }: { group: GroupSnapshot; onClose?: () => void }) {
  const { calls, others, offline, everyone, hold } = useMembers(group);
  const panel = useRef<HTMLElement>(null);
  const over = !!onClose;
  const close = useRef(onClose);
  useEffect(() => { close.current = onClose; });
  useEffect(() => {
    if (!over) return;
    panel.current?.focus();
    const press = ({ target }: Event) => {
      // Its button closes it by itself.
      if (panel.current?.contains(target as Node) || (target as Element).closest(opener)) return;
      close.current?.();
    };
    document.addEventListener('click', press);
    return () => {
      document.removeEventListener('click', press);
      // Whoever moved on already keeps their place.
      if (document.activeElement === document.body) document.querySelector<HTMLElement>(opener)?.focus();
    };
  }, [over]);
  const row = (member: GroupMember, online?: boolean) =>
    <div key={member.code} {...hold({ code: member.code, online })}><MemberCard group={group} member={member} /></div>;
  return (
    <aside ref={panel} id={membersPanel} className="members" aria-label="Members" data-over={over || undefined} tabIndex={-1} onKeyDown={event => {
      if (event.key !== 'Escape' || !onClose) return;
      event.stopPropagation();
      onClose();
    }}>
      {onClose && <div className="members__head"><h2>Members</h2><IconButton icon="close" label="Close members" onClick={onClose} /></div>}
      {calls.map(({ channel, members }) => <InCall key={channel.id} group={group} channel={channel} members={members} hold={hold} />)}
      {others.length > 0 && <NavSection title={'Online, ' + others.length}>{others.map(member => row(member, true))}</NavSection>}
      {offline.length > 0 && <NavSection title={'Offline, ' + offline.length}>{offline.map(member => row(member, false))}</NavSection>}
      {everyone.length > 0 && <NavSection title={'Everyone, ' + everyone.length}>{everyone.map(member => row(member))}</NavSection>}
    </aside>
  );
});

/** The people in one voice channel. In your own call it shows who is talking. */
function InCall({ group, channel, members, hold }: {
  group: GroupSnapshot; channel: GroupChannel; members: readonly GroupMember[]; hold: ReturnType<typeof useMembers>['hold'];
}) {
  const { call } = useGroups();
  const media = useCallMedia();
  const mine = inCall(call, { groupId: group.id, channelId: channel.id });
  const people = mine && media?.snapshot.kind === 'connected' ? callPeople(media.snapshot) : [];
  return <NavSection title={'In ' + channel.name + ', ' + members.length}>
    {members.map(member => <div key={member.code} {...hold({ code: member.code, online: true, channelId: channel.id })}>
      <MemberCard group={group} member={member} person={people.find(person => person.name === member.code)} />
    </div>)}
  </NavSection>;
}
