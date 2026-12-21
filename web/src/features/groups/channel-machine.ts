import type { GroupCommand, GroupReply, GroupResponse, GroupSnapshot } from '@/generated/protocol';
import type { GroupsState } from './groups-machine';

type Post = Extract<GroupCommand, { type: 'postMessage' }>;
type History = Extract<GroupCommand, { type: 'history' }>;
type Messages = Extract<GroupReply, { type: 'messages' }>;

/**
 * Closed has no private data. A matching history or send reply opens one page.
 * A refresh replaces that page, and successful sends move to latest. Only the
 * last confirmed nonce resets the composer. Interrupted sends retain just the
 * original post for explicit retry on the same account after reauthorization.
 * Close, policy denial, removal and blocks discard the page and any retry.
 * The parent socket machine owns request serialization and expiry.
 */
export type ChannelState =
  | { kind: 'closed' }
  | { kind: 'page'; page: Messages; query: History; lastSent?: string }
  | { kind: 'retry'; post: Post };

export function canRead(groups: GroupSnapshot[], target: History | Post) {
  return groups.some(group => group.id === target.groupId &&
    group.channels.some(channel => channel.id === target.channelId && channel.kind === 'text'));
}

export function matchesPage(command: History | Post, reply: GroupReply): reply is Messages {
  return reply.type === 'messages' && reply.channelId === command.channelId &&
    reply.groupId === command.groupId && reply.messages.length <= 30 &&
    (command.type === 'history' ? reply.ack === undefined : reply.ack === command.nonce);
}

export function channelAfter(chat: ChannelState, prior: GroupsState, next: GroupsState,
  response?: GroupResponse): ChannelState {
  const closed = { kind: 'closed' } as const;
  if (next.kind === 'failed') {
    if (next.error !== 'connection') return closed;
    if (prior.kind === 'pending' && prior.command.type === 'postMessage' && canRead(prior.groups, prior.command)) {
      return { kind: 'retry', post: prior.command };
    }
    return chat.kind === 'retry' ? chat : closed;
  }
  if (next.kind === 'recovered') return closed;
  if (next.kind !== 'ready' && next.kind !== 'pending') return chat.kind === 'retry' ? chat : closed;
  if (next.kind === 'pending' && next.command.type === 'block') return closed;
  if (chat.kind !== 'closed' && (prior.kind === 'ready' || prior.kind === 'pending') && prior.groups !== next.groups) {
    const target = chat.kind === 'page' ? chat.query : chat.post;
    const members = prior.groups.find(group => group.id === target.groupId)?.members;
    const current = next.groups.find(group => group.id === target.groupId)?.members;
    if (current?.some(member => member.blocked && !members?.some(old => old.code === member.code && old.blocked))) {
      return closed;
    }
  }
  if (prior.kind === 'pending' && next.kind === 'ready' && response?.requestId === prior.requestId) {
    const { command } = prior;
    const { result } = response;
    if (command.type === 'history' || command.type === 'postMessage') {
      if (!canRead(next.groups, command)) return closed;
      if (result.type === 'error') {
        if (result.error === 'unavailable' || result.error === 'rateLimited') {
          if (command.type === 'postMessage') return { kind: 'retry', post: command };
        }
        return closed;
      }
      if (!matchesPage(command, result.reply)) return closed;
      const { groupId, channelId } = command;
      return {
        kind: 'page', page: result.reply,
        query: command.type === 'history' ? command : { type: 'history', groupId, channelId },
        lastSent: command.type === 'postMessage' ? command.nonce : chat.kind === 'page' ? chat.lastSent : undefined,
      };
    }
  }
  if (chat.kind === 'closed') return chat;
  return canRead(next.groups, chat.kind === 'page' ? chat.query : chat.post) ? chat : closed;
}

export function validMessage(body: string) {
  return !!body.trim() && new TextEncoder().encode(body).length <= 1500 &&
    !Array.from(body).some(char => char !== '\n' && char !== '\t' && /\p{Cc}/u.test(char));
}
