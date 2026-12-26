import type { IconName } from '@/components/ui/icon';
import type { NotificationMode } from '@/generated/protocol';

/** What a text channel may tell you about, in the order that menus show. */
export const notificationModes = [
  { mode: 'all', label: 'All messages', icon: 'bell' },
  { mode: 'mentions', label: 'Mentions only', icon: 'at' },
  { mode: 'muted', label: 'Muted', icon: 'bell-off' },
] as const satisfies readonly { mode: NotificationMode; label: string; icon: IconName }[];
