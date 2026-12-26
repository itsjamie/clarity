import { useOutletContext } from 'react-router-dom';
import { HomePage } from '@/features/shell/components/home-page';
import type { RootOutletContext } from './root-route';

export function HomeRoute() {
  const { openCreateRoom, openLink, openPalette, openAddFriend } = useOutletContext<RootOutletContext>();
  return <HomePage onCreateRoom={openCreateRoom} onJoin={openLink} onSearch={openPalette} onAddFriend={openAddFriend} />;
}
