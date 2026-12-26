import type { ChatEntry } from '@/lib/chat/chat-log';
import { unreadMessages } from './room-panel-machine';

/**
 * Whether the chat keeps to its newest message.
 *
 *   following --scrolled away(latest)--> reading (nothing newer than latest yet)
 *   reading   --scrolled to the end | sent--> following
 *
 * While reading, new messages do not move the list. `seen` is the newest entry there was when the
 * reader left the end, so anything after it is news. No terminal state.
 */
export type ChatFollow = { kind: 'following' } | { kind: 'reading'; seen: number };

export type ChatFollowEvent =
  | { kind: 'scrolled'; atEnd: boolean; latest: number }
  | { kind: 'sent' };

export const FOLLOWING: ChatFollow = { kind: 'following' };

export function chatFollowTransition(follow: ChatFollow, event: ChatFollowEvent): ChatFollow {
  if (event.kind === 'sent' || event.atEnd) return follow.kind === 'following' ? follow : FOLLOWING;
  return follow.kind === 'reading' ? follow : { kind: 'reading', seen: event.latest };
}

/** How many messages came in below what the reader is looking at. */
export function newsBelow(follow: ChatFollow, entries: readonly ChatEntry[]): number {
  return follow.kind === 'reading' ? unreadMessages(entries, follow.seen) : 0;
}
