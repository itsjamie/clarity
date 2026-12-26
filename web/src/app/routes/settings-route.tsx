import { useCallback, useEffect } from 'react';
import { Navigate, useLocation, useNavigate, useParams } from 'react-router-dom';
import { SettingsPage } from '@/features/settings/components/settings-page';
import { lastSection, rememberSection, sectionOfAnchor, settingsFor, settingsSection, type SettingsSection } from '@/features/settings/sections';
import { useBack } from '@/hooks/use-back';
import { usePhone } from '@/hooks/use-media';
import { useSessionState } from '@/hooks/use-session-state';
import { identityStore } from '@/lib/presence/presence-service';

/** One section of the settings. A phone shows the list of them first. */
export function SettingsRoute() {
  const { section: id } = useParams();
  const { hash } = useLocation();
  const navigate = useNavigate();
  const phone = usePhone();
  const { status } = useSessionState(identityStore);
  const listed = settingsFor(status).flatMap(group => group.sections.map(item => item.id));
  const known = (wanted?: SettingsSection) => listed.find(item => item === wanted);
  const section = known(settingsSection(id));
  const home = status === 'unsupported' ? '/welcome' : '/';
  const leave = useBack(useCallback(() => { void navigate(phone ? '/settings' : home, { replace: true }); }, [home, navigate, phone]));
  useEffect(() => { if (section) rememberSection(section); }, [section]);
  if (section) return <SettingsPage key={section} section={section} onBack={leave} />;
  const target = known(sectionOfAnchor(hash));
  if (phone && !target) return id === undefined ? null : <Navigate replace to="/settings" />;
  return <Navigate replace to={'/settings/' + (target ?? known(lastSection()) ?? listed[0])} />;
}
