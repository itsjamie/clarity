import { useOutletContext } from 'react-router-dom';
import { FriendsPage } from '@/features/shell/components/friends-page';
import type { RootOutletContext } from './root-route';

export function FriendsRoute() {
  const { openAddFriend } = useOutletContext<RootOutletContext>();
  return <FriendsPage onAddFriend={openAddFriend} />;
}
