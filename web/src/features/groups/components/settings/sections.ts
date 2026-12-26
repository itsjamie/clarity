import type { IconName } from '@/components/ui/icon';
import type { GroupSection } from '../../session/place-machine';

/** What the list of group settings and the page of each section call it. */
export const groupSections: Record<GroupSection, { title: string; icon: IconName }> = {
  overview: { title: 'Overview', icon: 'info' },
  channels: { title: 'Channels', icon: 'hash' },
  members: { title: 'Members', icon: 'people' },
  invitations: { title: 'Invitations', icon: 'person-add' },
  banned: { title: 'Banned', icon: 'ban' },
};
