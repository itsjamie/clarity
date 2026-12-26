import type { ComponentType } from 'react';
import { Page } from '@/components/layout/page';
import { useEscape } from '@/hooks/use-escape';
import type { GroupSnapshot } from '@/generated/protocol';
import type { GroupSection } from '../../session/place-machine';
import { Banned } from './banned';
import { Channels } from './channels';
import { Invitations } from './invitations';
import { Members } from './members';
import { Overview } from './overview';
import { groupSections } from './sections';

const content: Record<GroupSection, ComponentType<{ group: GroupSnapshot }>> = {
  overview: Overview, channels: Channels, members: Members, invitations: Invitations, banned: Banned,
};

/** One section of the settings of a group. Give it the group and the section as
 * its key. */
export function GroupSettings({ group, section, onBack }: { group: GroupSnapshot; section: GroupSection; onBack: () => void }) {
  useEscape(onBack);
  const Content = content[section];
  return <Page {...groupSections[section]} context={group.name} onBack={onBack}><Content group={group} /></Page>;
}
