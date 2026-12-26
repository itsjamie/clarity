import { useLocation } from 'react-router-dom';
import { Badge } from '@/components/ui/badge';
import { Keys } from '@/components/ui/keys';
import { NavRow } from '@/components/ui/nav-row';
import { shortcutKeys } from '../lib/shortcut-keys';
import { useFriendRequests } from '../lib/use-friend-requests';
import { DirectList, FriendList } from './home-lists';

export function HomeSidebar({ onSearch, onAddFriend }: { onSearch: () => void; onAddFriend: () => void }) {
  const { pathname } = useLocation();
  const requests = useFriendRequests().length;
  return (
    <nav className="sidebar" aria-label="Home">
      <NavRow icon="search" label="Search" status={<Keys shortcut={shortcutKeys('palette')!} />} onClick={onSearch} />
      <NavRow icon="home" label="Home" to="/" selected={pathname === '/'} />
      <NavRow icon="people" label="Friends" to="/friends" selected={pathname === '/friends'} unread={requests > 0}
        badge={requests > 0 && <Badge count={requests} kind="request" />} />
      <DirectList />
      <FriendList onAdd={onAddFriend} />
    </nav>
  );
}
