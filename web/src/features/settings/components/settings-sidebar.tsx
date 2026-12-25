import { useCallback } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { Page } from '@/components/layout/page';
import { Icon } from '@/components/ui/icon';
import { NavRow, NavSection } from '@/components/ui/nav-row';
import { RowList } from '@/features/groups/components/settings/row-list';
import { useBack } from '@/hooks/use-back';
import { usePhone } from '@/hooks/use-media';
import { useSessionState } from '@/hooks/use-session-state';
import { identityStore } from '@/lib/presence/presence-service';
import { settingsFor, settingsSection } from '../sections';

/** The sections of the app settings. On a wide screen, changing the section
 * replaces the page in the browser history, so Back leads out of settings. A
 * phone shows them as a page, with Back where there are no tabs. */
export function SettingsSidebar() {
  const current = settingsSection(useLocation().pathname.split('/')[2]);
  const { status } = useSessionState(identityStore);
  const groups = settingsFor(status);
  const navigate = useNavigate();
  const leave = useBack(useCallback(() => { void navigate('/welcome', { replace: true }); }, [navigate]));
  if (usePhone()) return (
    <Page title="Settings" icon="settings" onBack={status === 'unsupported' ? leave : undefined}>
      <nav className="settings-list" aria-label="Settings">
        {groups.map(({ title, sections }) => <RowList key={title} title={title}>
          {sections.map(({ id, title, icon }) => <NavRow key={id} icon={icon} label={title} to={'/settings/' + id} status={<Icon name="chevron-right" size={16} />} />)}
        </RowList>)}
      </nav>
    </Page>
  );
  return (
    <nav className="sidebar" aria-label="Settings">
      {groups.map(({ title, sections }) => <NavSection key={title} title={title}>
        {sections.map(({ id, title, icon }) => <NavRow key={id} icon={icon} label={title} to={'/settings/' + id} replace selected={id === current} />)}
      </NavSection>)}
    </nav>
  );
}
