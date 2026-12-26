import type { GroupSnapshot } from '@/generated/protocol';
import { Page } from '@/components/layout/page';
import { Icon } from '@/components/ui/icon';
import { NavRow, NavSection } from '@/components/ui/nav-row';
import { usePhone } from '@/hooks/use-media';
import { useGroups } from '../../session/groups-context';
import { entrance, sectionsFor, type GroupSection } from '../../session/place-machine';
import { RowList } from '../settings/row-list';
import { groupSections } from '../settings/sections';

/** The settings of one group, by section. On a wide screen, changing the section
 * replaces the page in the browser history, so Back leads out of the settings.
 * A phone shows them as a page, like the settings of the app. */
export function GroupSettingsSidebar({ group }: { group: GroupSnapshot }) {
  const { code, place, places, go } = useGroups();
  const phone = usePhone();
  const current = place.kind === 'group-settings' ? place.section : undefined;
  const label = 'Settings of ' + group.name;
  const rowOf = (section: GroupSection) => <NavRow key={section} icon={groupSections[section].icon} label={groupSections[section].title}
    {...(phone ? { status: <Icon name="chevron-right" size={16} /> } : { selected: section === current })}
    onClick={() => go({ kind: 'group-settings', groupId: group.id, section }, { replace: !phone })} />;
  const sections = sectionsFor(group, code);
  if (phone) return (
    <Page title="Group settings" context={group.name} onBack={() => go(entrance(group, places.channels[group.id]), { list: true })}>
      <nav aria-label={label}><RowList>{sections.map(rowOf)}</RowList></nav>
    </Page>
  );
  return (
    <nav className="sidebar" aria-label={label}>
      <NavSection title="Group settings">{sections.map(rowOf)}</NavSection>
    </nav>
  );
}
