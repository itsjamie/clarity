import type { ComponentProps } from 'react';
import { Badge } from '@/components/ui/badge';
import { NavRow } from '@/components/ui/nav-row';
import type { GroupChannel } from '@/generated/protocol';
import { markOf } from '../notifications';
import { MutedState } from './muted-state';

/** A channel or a direct message in a list. A muted one asks for nothing. */
export function ConversationRow({ channel, direct, ...row }: { channel: GroupChannel; direct?: boolean } & Omit<ComponentProps<typeof NavRow>, 'badge' | 'dimmed' | 'status' | 'unread'>) {
  const mark = markOf(channel, direct);
  const muted = channel.notificationMode === 'muted';
  return <NavRow {...row} unread={mark.count > 0} dimmed={muted} status={muted && <MutedState channel={channel} />}
    badge={mark.count > 0 && <Badge {...mark} />} />;
}
