import { StatusIcon } from '@/components/ui/status-icon';
import type { GroupRole } from '@/generated/protocol';

/** Plain members have no mark. */
export function MemberRole({ role }: { role: GroupRole }) {
  if (role === 'owner') return <StatusIcon icon="crown" label="Owner" />;
  return role === 'moderator' ? <StatusIcon icon="shield" label="Moderator" /> : null;
}
