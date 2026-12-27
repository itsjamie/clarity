import { useLocation } from 'react-router-dom';
import { Badge } from '@/components/ui/badge';
import { NavRow } from '@/components/ui/nav-row';
import { useFriendRequests } from '../lib/use-friend-requests';
import { DirectList, FriendList } from './home-lists';

export function HomeSidebar({ onAddFriend }: { onAddFriend: () => void }) {
  const { pathname } = useLocation();
  const requests = useFriendRequests().length;
  return (
    <nav className="sidebar" aria-label="Home">
      <NavRow icon="home" label="Home" to="/" selected={pathname === '/'} />
      <NavRow icon="people" label="Friends" to="/friends" selected={pathname === '/friends'} unread={requests > 0}
        badge={requests > 0 && <Badge count={requests} kind="request" />} />
      <DirectList />
      <FriendList onAdd={onAddFriend} />
    </nav>
  );
}
