import type { GroupSnapshot } from '@/generated/protocol';
import { sameConversation, type Conversation } from './channel-machine';

/**
 * What arrives in the conversation that someone is reading. A new message
 * counts as unread until it is on screen and the server knows that. A mark that
 * comes and goes with every message would only distract, so it waits a moment.
 *
 * - `none`: every list shows what the server says.
 * - `caughtUp`: someone reads the end of `at`, and nothing there is unread.
 * - `arriving`: something new came in there. Lists do not mark it yet.
 *
 * `changed` follows every change of the groups or of the messages on screen.
 * `reading` is the conversation with someone's eyes on its end, if there is
 * one. News begins only after all else there was read, and it starts over with
 * each other number of unread messages. It ends when they were read, or when
 * nobody reads there anymore.
 * `late` ends it too, because a dialog may cover the messages. It names the
 * ticket of what it waited for, so an old one changes nothing.
 *
 * No terminal state.
 */
export type News =
  | { kind: 'none' }
  | { kind: 'caughtUp'; at: Conversation }
  | { kind: 'arriving'; at: Conversation; unread: number; ticket: number };

export type NewsEvent =
  | { kind: 'changed'; reading?: { at: Conversation; unread: number }; ticket: number }
  | { kind: 'late'; ticket: number };

export const noNews: News = { kind: 'none' };

export function newsTransition(news: News, event: NewsEvent): News {
  if (event.kind === 'late') return news.kind === 'arriving' && news.ticket === event.ticket ? noNews : news;
  const { reading, ticket } = event;
  if (!reading) return noNews;
  const { at, unread } = reading;
  const same = news.kind !== 'none' && sameConversation(news.at, at);
  if (unread === 0) return same && news.kind === 'caughtUp' ? news : { kind: 'caughtUp', at };
  if (!same) return noNews;
  return news.kind === 'arriving' && news.unread === unread ? news : { kind: 'arriving', at, unread, ticket };
}

/** The groups as lists show them. */
export function withoutNews(groups: GroupSnapshot[], news: News): GroupSnapshot[] {
  if (news.kind !== 'arriving') return groups;
  const { groupId, channelId } = news.at;
  return groups.map(group => group.id !== groupId ? group : {
    ...group, channels: group.channels.map(channel => channel.id !== channelId ? channel : { ...channel, unread: 0, mentions: 0 }),
  });
}
