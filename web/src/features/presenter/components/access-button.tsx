import { BarButton } from '@/components/room/bar-button';
import type { RoomAccessPolicy } from '@/generated/protocol';

import { ACCESS } from './presenter-view';

/** Says in the header who can watch, and opens the settings for it. */
export function AccessButton({ policy, onOpen }: { policy: RoomAccessPolicy; onOpen: () => void }) {
  const { icon, words } = ACCESS[policy];
  return <BarButton size="sm" icon={icon} label="Access" value={words} onClick={onOpen} />;
}
