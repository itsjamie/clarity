import { Navigate, useLocation } from 'react-router-dom';
import { GroupsPage } from '@/features/groups/components/groups-page';
import { sectionOfAnchor } from '@/features/settings/sections';

export function GroupsRoute() {
  const { hash } = useLocation();
  // Privacy and devices used to be a part of this page.
  const section = sectionOfAnchor(hash);
  return section ? <Navigate replace to={'/settings/' + section} /> : <GroupsPage />;
}
