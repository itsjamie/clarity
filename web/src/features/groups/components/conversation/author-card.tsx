import { PopoverPanel } from '@/components/ui/popover';
import type { GroupSnapshot } from '@/generated/protocol';
import { useGroups } from '../../session/groups-context';
import { MemberActions } from '../settings/member-actions';
import type { OpenCard } from './card-machine';
import { MemberDetails } from './member-card';

/** The card of someone who wrote here. A history has hundreds of names, and
 * one card serves all of them. */
export function AuthorCard({ group, card, onClose }: { group: GroupSnapshot; card: OpenCard; onClose: () => void }) {
  const { nameOf } = useGroups();
  const member = card.kind !== 'none' && group.members.find(({ code }) => code === card.code);
  if (!member) return null;
  return <MemberActions key={member.code} group={group} member={member}>{actions => card.kind === 'open' &&
    <PopoverPanel label={nameOf(member.code)} width={296} anchor={card.anchor} origin={card.origin} keyboard={card.keyboard} onClose={onClose}>
      {close => <MemberDetails group={group} member={member} actions={actions} close={close} />}
    </PopoverPanel>}
  </MemberActions>;
}
