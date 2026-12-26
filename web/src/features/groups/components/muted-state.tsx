import { countWords } from '@/components/ui/count-words';
import { StatusIcon } from '@/components/ui/status-icon';
import type { GroupChannel } from '@/generated/protocol';

/** The bell of a muted conversation, and how much waits in it. It asks for nothing, so it is no badge. */
export function MutedState({ channel: { unread = 0, mentions = 0 } }: { channel: GroupChannel }) {
  const label = ['Muted', unread > 0 && countWords(unread, 'unread'), mentions > 0 && countWords(mentions, 'mention')].filter(Boolean).join(', ');
  return <StatusIcon icon="bell-off" label={label} count={unread} />;
}
