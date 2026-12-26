import type { GroupSnapshot } from '@/generated/protocol';
import { callTarget } from '../../session/call-state';
import { useGroups } from '../../session/groups-context';
import { ConfirmCommand } from '../confirm-command';

export function LeaveGroup({ group, onClose }: { group: GroupSnapshot; onClose: () => void }) {
  const inCall = callTarget(useGroups().call)?.groupId === group.id;
  return <ConfirmCommand title={'Leave ' + group.name + '?'} confirm="Leave group"
    body={(inCall ? 'You also leave its call. ' : '') + 'You lose its channels, and need a new invitation to come back.'}
    command={{ type: 'leave', groupId: group.id }} onClose={onClose} />;
}
