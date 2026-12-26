import type { ChannelMessage, GroupCommand, GroupError, GroupReply, GroupResponse, GroupSnapshot, Reaction, ReplyTarget } from '@/generated/protocol';
import { fiveReactions } from '@/lib/emoji/emoji-list';
import type { GroupsState } from './groups-machine';

/** Where messages live: a text channel of a group or of a DM. */
export interface Conversation { groupId: string; channelId: string }

export type Post = Extract<GroupCommand, { type: 'postMessage' }>;
export type Read = Extract<GroupCommand, { type: 'history' | 'searchMessages' }>;
type MarkRead = Extract<GroupCommand, { type: 'markRead' }>;
type Messages = Extract<GroupReply, { type: 'messages' }>;
type Change = Extract<GroupCommand, { type: 'editMessage' | 'deleteMessage' }>;
type ReactionCommand = Extract<GroupCommand, { type: 'react' | 'setReaction' }>;
type ChannelCommand = ReactionCommand | Read | Post | MarkRead | Change;

export function isChannelCommand(command: GroupCommand): command is ChannelCommand {
  return command.type === 'react' || command.type === 'setReaction' || command.type === 'history' || command.type === 'searchMessages' || command.type === 'postMessage' || command.type === 'markRead' ||
    command.type === 'editMessage' || command.type === 'deleteMessage';
}

export function sameConversation(a: Conversation | undefined, b: Conversation | undefined) {
  return !!a && !!b && a.groupId === b.groupId && a.channelId === b.channelId;
}

export function conversationKey({ groupId, channelId }: Conversation) {
  return groupId + '/' + channelId;
}

export function conversationOf(key: string): Conversation {
  const [groupId = '', channelId = ''] = key.split('/');
  return { groupId, channelId };
}

/** Searches and empty or fully read pages have no target. A page with unread
 * messages offers one automatic advance through its newest one. An attempt
 * leaves only manual retry until a newer one arrives or the view is retired.
 * Polls that find the same one cannot create an automatic write loop. Unread
 * messages further up than the page only offer manual advancement. */
type ReadMarker = { kind: 'none' } | { kind: 'available' | 'manual' | 'submitted'; command: MarkRead };

function marker(chat: ChannelState, page: Messages, query: Read, groups: GroupSnapshot[]): ReadMarker {
  const tail = page.messages.at(-1);
  if (query.type === 'searchMessages' || !tail || isArchive(groups, page)) return { kind: 'none' };
  const { groupId, channelId } = page;
  const command = { type: 'markRead', groupId, channelId, through: tail.id } as const;
  const submitted = chat.kind === 'page' && chat.read.kind === 'submitted' && chat.read.command.through === tail.id &&
    sameConversation(chat.query, page);
  if (!page.messages.some(message => message.unread)) {
    const count = groups.find(group => group.id === groupId)?.channels.find(channel => channel.id === channelId)?.unread;
    return page.hasOlder && count && !submitted ? { kind: 'manual', command } : { kind: 'none' };
  }
  if (submitted) return chat.read;
  return { kind: 'available', command };
}

/** One run of messages without gaps up to the newest, and the read it came
 * from: the history or a search, never with a cursor. The identity of the query
 * anchors the scroll position. Polls, older messages and changes in place keep
 * it, moving to something else replaces it. */
export interface Shown { page: Messages; query: Read }

type Next =
  | { kind: 'none' }
  | { kind: 'loading'; query: Read }
  | { kind: 'failed'; query: Read; error: GroupError };

/**
 * The conversation on screen.
 * Closed has no private data. Open enters loading with a new query, and only
 * the reply to that exact query object opens the page. Whatever retires a
 * read (another conversation, closing, lost access) drops or replaces its
 * query, so a late reply matches nothing and shows nothing.
 * A page is one run of messages that grows while someone reads back. Replies
 * hold up to 30 of them, so each is a part of the run: its end, or what
 * comes before the message that the read names. A part replaces whatever
 * the run held in its place, so changed and deleted messages go with it. A part
 * for a message that is no longer in the run changes nothing. If the end moved
 * on too far to meet the run, the run starts again from there.
 * A page stays on screen while next reads something else: older messages, a
 * search, the latest messages, or the same ones again after a lost connection.
 * A next read that fails leaves the page and offers a retry. A read with
 * nothing on screen ends in failed instead, which keeps only the query.
 * Loading reads, in either place, are requested as soon as the socket is free.
 * Polls and unread refreshes reread parts of the page. One that finds the
 * server busy changes nothing. Any other refusal drops the page, except about
 * a message that no longer exists. That one was deleted, so it leaves the run,
 * and the part around it is read instead. The terms of a refused search are at
 * fault, not the channel.
 * A reply to a write only updates an open page of its own conversation. It
 * brings the end of the history. A confirmed edit or deletion also changes its
 * message further up, and in a search. A post from a search moves to the latest
 * messages. A reaction brings the part it asked for. A denied write closes the
 * conversation. Any other refused write changes nothing here.
 * Policy denial, account recovery, a new block, a DM that changed state, lost
 * text access and requests to block, end or erase all close it at once, even
 * during a read. The session opens it again from the new roster when it is
 * still on screen, except for an archive, which only the user opens.
 * An idle history is reread at its end on new or unaccounted unread messages,
 * or when a linked read leaves more visible unread posts than the shared count,
 * after a roster push or a completed non-channel command. A channel reply never
 * triggers another read. `Readings` tells what else on screen is old. Searches
 * keep their terms and never mark read. No terminal state.
 */
export type ChannelState =
  | { kind: 'closed' }
  | { kind: 'loading'; query: Read }
  | ({ kind: 'page'; read: ReadMarker; next: Next } & Shown)
  | { kind: 'failed'; query: Read; error: GroupError };

type Page = Extract<ChannelState, { kind: 'page' }>;

export type ChannelEvent =
  | { kind: 'open'; target: Conversation; kept?: Shown }
  /** Reads something else in place. What is kept of it shows at once. */
  | { kind: 'turn'; query: Read; kept?: Shown }
  | { kind: 'older' | 'retry' | 'close' };

const closed = { kind: 'closed' } as const;
const none = { kind: 'none' } as const;
const latest = ({ groupId, channelId }: Conversation): Read => ({ type: 'history', groupId, channelId });

/** Shows what is kept, and catches up with the server. */
const again = (kept: Shown): ChannelState => ({ kind: 'page', ...kept, read: none, next: { kind: 'loading', query: kept.query } });

export function channelTransition(chat: ChannelState, event: ChannelEvent): ChannelState {
  switch (event.kind) {
    case 'close':
      return chat.kind === 'closed' ? chat : closed;
    case 'open': {
      const { target, kept } = event;
      if (chat.kind === 'closed' || !sameConversation(chat.query, target)) {
        return kept ? again(kept) : { kind: 'loading', query: latest(target) };
      }
      // Coming back to it catches up in place.
      if (chat.kind === 'failed') return { kind: 'loading', query: chat.query };
      return chat.kind === 'loading' || chat.next.kind === 'loading' ? chat
        : { ...chat, next: { kind: 'loading', query: chat.query } };
    }
    case 'turn':
      if (chat.kind === 'closed' || !sameConversation(chat.query, event.query)) return chat;
      if (event.kept) return again(event.kept);
      return chat.kind === 'page' ? { ...chat, next: { kind: 'loading', query: event.query } }
        : { kind: 'loading', query: event.query };
    case 'older': {
      const before = chat.kind === 'page' && chat.page.hasOlder && chat.page.messages[0]?.id;
      return before && chat.next.kind === 'none'
        ? { ...chat, next: { kind: 'loading', query: { ...chat.query, before } } } : chat;
    }
    case 'retry':
      if (chat.kind === 'failed') return { kind: 'loading', query: chat.query };
      return chat.kind === 'page' && chat.next.kind === 'failed'
        ? { ...chat, next: { kind: 'loading', query: chat.next.query } } : chat;
  }
}

/** The read that still has to be requested or answered. */
export function wantedRead(chat: ChannelState) {
  if (chat.kind === 'loading') return chat.query;
  if (chat.kind === 'page' && chat.next.kind === 'loading') return chat.next.query;
}

/** Whether it shows the history, and not a search. */
export function onLatest(query: Read) {
  return query.type === 'history';
}

/** Whether a command brings a part of the run that this read began. */
function sameRun(run: Read, command: ChannelCommand) {
  const terms = (of: ChannelCommand) => 'query' in of ? of.query : undefined;
  return sameConversation(run, command) && terms(run) === terms(command);
}

/** Whether a reply has its place in the run on screen. */
export function hasPlace({ page, query }: Shown, command: ChannelCommand, reply: Messages) {
  return sameRun(query, command) && endOf(page, reply, cursorOf(command)) >= 0;
}

/** The message that the part of a command ends before. Without one that is the
 * end of the conversation. */
export function cursorOf(command: ChannelCommand) {
  return 'before' in command ? command.before : undefined;
}

/** How much of a long page stays in memory for someone who read it to its end. */
const KEPT = 60;

/** The page to keep for a quick return. Searches are not. Someone further up
 * finds everything again that led there. */
export function keptPage(chat: ChannelState, atEnd: boolean): Shown | undefined {
  if (chat.kind !== 'page' || !onLatest(chat.query)) return;
  const { page, query } = chat;
  return { query, page: atEnd && page.messages.length > KEPT ? { ...page, messages: page.messages.slice(-KEPT), hasOlder: true } : page };
}

// Called after channelAfter has applied access changes. Never interrupt a
// command or replay a draft to catch up on unread.
export function unreadRefresh(chat: ChannelState, prior: GroupsState, next: GroupsState) {
  if (chat.kind !== 'page' || !onLatest(chat.query) || wantedRead(chat) ||
      next.kind !== 'ready' || !canRead(next.groups, chat.query)) return;
  if (prior.kind !== 'ready' && (prior.kind !== 'pending' || isChannelCommand(prior.command))) return;
  const { groupId, channelId } = chat.query;
  const unread = (groups: GroupSnapshot[]) => groups.find(group => group.id === groupId)
    ?.channels.find(channel => channel.id === channelId)?.unread ?? 0;
  const count = unread(next.groups);
  // A push during a command already updated prior.groups. Compare with
  // the page too, but don't chase unread messages further up than it reaches.
  const visible = chat.page.messages.filter(m => m.unread).length;
  if (count < visible || count > unread(prior.groups) ||
      (count > visible && (!visible || !chat.page.hasOlder))) return chat.query;
}

export function canRead(groups: GroupSnapshot[], target: ChannelCommand) {
  return groups.some(group => group.id === target.groupId && (!group.direct || group.direct.state === 'active' ||
      (group.direct.state === 'archived' && (target.type === 'history' || target.type === 'searchMessages'))) &&
    group.channels.some(channel => channel.id === target.channelId && channel.kind === 'text'));
}

/** Whether a conversation on screen may be read without the user asking.
 * An archive needs that each time. */
export function opensItself(groups: GroupSnapshot[], target: Conversation) {
  return canRead(groups, latest(target)) && !isArchive(groups, target);
}

/** Whether this is the copy that stays of an ended DM. */
export function isArchive(groups: GroupSnapshot[], { groupId }: Pick<Conversation, 'groupId'>) {
  return groups.some(group => group.id === groupId && group.direct?.state === 'archived');
}

/** The server answers with at most this many messages. */
export const partLimit = 30;

export function matchesPage(command: ChannelCommand, reply: GroupReply): reply is Messages {
  return reply.type === 'messages' && reply.channelId === command.channelId &&
    reply.groupId === command.groupId && reply.messages.length <= partLimit &&
    (command.type === 'postMessage' ? reply.ack === command.nonce : reply.ack === undefined);
}

/** Whether anything read under the first roster must go under the second. */
export function accessChanged(before: GroupSnapshot[], after: GroupSnapshot[], target: Conversation) {
  if (before === after) return false;
  const previous = before.find(group => group.id === target.groupId);
  const current = after.find(group => group.id === target.groupId);
  return !canRead(after, latest(target)) || previous?.direct?.state !== current?.direct?.state ||
    !!current?.members.some(member => member.blocked && !previous?.members.some(old => old.code === member.code && old.blocked));
}

/** One step of the socket. Before is the last confirmed roster, which can come
 * from an earlier socket. */
export interface Step {
  prior: GroupsState;
  next: GroupsState;
  before: GroupSnapshot[];
  response?: GroupResponse;
}

export function channelAfter(chat: ChannelState, { prior, next, before, response }: Step): ChannelState {
  if (chat.kind === 'closed') return chat;
  if (next.kind === 'recovered') return closed;
  if (next.kind === 'failed') return next.error === 'connection' ? interrupted(chat) : closed;
  if (next.kind !== 'ready' && next.kind !== 'pending') return chat;
  if (prior.kind === 'ready' && next.kind === 'pending') {
    const { command } = next;
    if (command.type === 'block') return closed;
    if ((command.type === 'endDirect' || command.type === 'eraseArchive') && chat.query.groupId === command.id) return closed;
    return command.type === 'markRead' && chat.kind === 'page' && chat.read.kind !== 'none' &&
      sameConversation(chat.query, command) && chat.read.command.through === command.through
      ? { ...chat, read: { kind: 'submitted', command } } : chat;
  }
  if (accessChanged(before, next.groups, chat.query)) return closed;
  if (prior.kind !== 'pending' || next.kind !== 'ready' || response?.requestId !== prior.requestId ||
      !isChannelCommand(prior.command)) return chat;
  const { result } = response;
  if (result.type === 'error') return refused(chat, prior.command, result.error);
  return matchesPage(prior.command, result.reply) ? received(chat, prior.command, result.reply, next.groups) : closed;
}

/** The kept pages that an open page would survive this step with. */
export function keptAfter(kept: ReadonlyMap<string, Shown>, step: Step): ReadonlyMap<string, Shown> {
  const pages = [...kept].filter(([, shown]) =>
    channelAfter({ kind: 'page', ...shown, read: none, next: none }, { ...step, response: undefined }).kind !== 'closed');
  return pages.length === kept.size ? kept : new Map(pages);
}

/** An open page needs to catch up, and anything else on its way is wanted
 * again. Whoever is still at the top asks for older messages again. */
function interrupted(chat: Exclude<ChannelState, { kind: 'closed' }>): ChannelState {
  if (chat.kind !== 'page') return chat.kind === 'loading' ? chat : { kind: 'loading', query: chat.query };
  return chat.next.kind === 'loading' && chat.next.query.before === undefined ? chat
    : { ...chat, next: { kind: 'loading', query: chat.query } };
}

function refused(chat: Exclude<ChannelState, { kind: 'closed' }>, command: ChannelCommand, error: GroupError): ChannelState {
  if (command.type !== 'history' && command.type !== 'searchMessages') {
    return error === 'forbidden' && sameConversation(chat.query, command) ? closed : chat;
  }
  const awaited = command === wantedRead(chat);
  const part = chat.kind === 'page' && sameRun(chat.query, command);
  if (!awaited && !part) return chat;
  const busy = error === 'unavailable' || error === 'rateLimited';
  if (busy && !awaited) return chat;
  if (part && error === 'notFound' && command.before !== undefined) return withoutCursor(chat, command.before, awaited);
  // The page itself is still fine when only the move away from it failed.
  const intact = busy || (!part && error === 'invalid' && command.type === 'searchMessages');
  return chat.kind === 'page' && intact ? { ...chat, next: { kind: 'failed', query: command, error } }
    : { kind: 'failed', query: part ? chat.query : command, error };
}

/** The message that a part ends at was deleted. The part that ends one part
 * further down shows what is left around it. Each try is closer to the end,
 * which needs no such message, so they cannot go on forever. */
function withoutCursor(chat: Page, id: string, awaited: boolean): ChannelState {
  const at = chat.page.messages.findIndex(message => message.id === id);
  const page = without(chat.page, id);
  const next = awaited ? none : chat.next;
  if (at < 0 || next.kind !== 'none') return { ...chat, page, next };
  const before = page.messages[at + partLimit - 1]?.id;
  return { ...chat, page, next: { kind: 'loading', query: before === undefined ? chat.query : { ...chat.query, before } } };
}

function received(chat: Exclude<ChannelState, { kind: 'closed' }>, command: ChannelCommand, reply: Messages,
  groups: GroupSnapshot[]): ChannelState {
  const show = (page: Messages, query: Read, next: Next): ChannelState =>
    ({ kind: 'page', page, query, read: marker(chat, page, query, groups), next: reachable(next, page) });
  const reading = command.type === 'history' || command.type === 'searchMessages';
  const awaited = reading && command === wantedRead(chat);
  const part = chat.kind === 'page' && sameRun(chat.query, command);
  if (reading && !part) return awaited ? show(reply, command, none) : chat;
  if (chat.kind !== 'page' || !sameConversation(chat.query, command)) return chat;
  const { page, query, next } = chat;
  if (reading) {
    const caughtUp = next.kind === 'failed' && sameRun(next.query, command) && next.query.before === command.before;
    return show(spliced(page, reply, command.before), query, awaited || caughtUp ? none : next);
  }
  if (command.type === 'react' || command.type === 'setReaction') {
    return part ? show(spliced(page, reply, command.before), query, next) : chat;
  }
  if (command.type === 'postMessage') {
    const moved = next.kind === 'loading' ? next : none;
    return part ? show(spliced(page, reply), query, moved) : show(reply, latest(command), moved);
  }
  const changed = command.type === 'deleteMessage' ? without(page, command.messageId)
    : command.type === 'editMessage' ? edited(page, command) : page;
  return show(part ? spliced(changed, reply) : changed, query, next);
}

/** Nobody waits for messages older than one that left the page. */
function reachable(next: Next, { messages }: Messages): Next {
  return next.kind === 'none' || next.query.before === undefined || messages.some(({ id }) => id === next.query.before) ? next : none;
}

/** Where a part ends in the run: before a message, or at the end. If that
 * message was deleted on the way, the last one of the part tells. */
function endOf({ messages }: Messages, part: Messages, before?: string) {
  if (before === undefined) return messages.length;
  const place = (id?: string) => messages.findIndex(message => message.id === id);
  const end = place(before);
  const last = end < 0 ? place(part.messages.at(-1)?.id) : -1;
  return last < 0 ? end : last + 1;
}

/** Puts a part in its place in the run. What is older stays if the two meet,
 * unless the server says that nothing is. A message that did not change stays
 * the same object, and so does a run, so nothing on screen has to follow. */
function spliced(run: Messages, part: Messages, before?: string): Messages {
  const { messages } = run;
  const end = endOf(run, part, before);
  if (end < 0) return run;
  const start = messages.findIndex(({ id }) => id === part.messages[0]?.id);
  const older = !part.hasOlder || start < 0 || start > end ? [] : messages.slice(0, start);
  // Unread messages are the newest ones. With none at the end, none are left.
  const read = before === undefined && !part.messages.some(({ unread }) => unread);
  const known = new Map(messages.map(message => [message.id, message]));
  const next = [
    ...older.map(message => read && message.unread ? { ...message, unread: false } : message),
    ...part.messages.map(message => renewed(message, known.get(message.id))),
    ...messages.slice(end),
  ];
  const hasOlder = older.length > 0 ? run.hasOlder : part.hasOlder;
  return hasOlder === run.hasOlder && next.length === messages.length && next.every((message, index) => message === messages[index])
    ? run : { ...run, messages: next, hasOlder };
}

/** A message as it is now. The server sorts its emoji by the first reaction that
 * is left, so they would change places when somebody takes that one back. Here
 * those that were there stay where they are, and new ones stand at the end. */
function renewed(message: ChannelMessage, old?: ChannelMessage): ChannelMessage {
  if (!old) return message;
  const places = old.emojiReactions?.map(({ emoji }) => emoji) ?? [];
  const place = (emoji: string) => places.indexOf(emoji) + 1 || places.length + 1;
  const emojiReactions = message.emojiReactions && [...message.emojiReactions].sort((a, b) => place(a.emoji) - place(b.emoji));
  const next = emojiReactions ? { ...message, emojiReactions } : message;
  return JSON.stringify(old) === JSON.stringify(next) ? old : next;
}

function without(run: Messages, id: string): Messages {
  return run.messages.some(message => message.id === id) ? { ...run, messages: run.messages.filter(message => message.id !== id) } : run;
}

/** The server counts revisions, and accepts an edit only of the current one. */
function edited(run: Messages, { messageId, revision, body }: Extract<Change, { type: 'editMessage' }>): Messages {
  return { ...run, messages: run.messages.map(message =>
    message.id === messageId && message.revision === revision ? { ...message, body, revision: revision + 1 } : message) };
}

/** The server rejects control characters in a search. Pasted text can hold
 * tabs, so treat them as spaces. An empty term is not a search. */
export function searchTerm(input: string) {
  return input.replace(/\p{Cc}+/gu, ' ').trim();
}

/** How much more fits into a message. The server counts bytes, and people
 * count characters. Below zero, that many of them have to go from the end. */
export function messageRoom(body: string) {
  let left = 3072;
  let over = 0;
  for (const char of body) {
    const code = char.codePointAt(0)!;
    left -= code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    if (left < 0) over++;
  }
  return left < 0 ? -over : left;
}

export function validMessage(body: string) {
  return !!body.trim() && messageRoom(body) >= 0 &&
    !Array.from(body).some(char => char !== '\n' && char !== '\t' && /\p{Cc}/u.test(char));
}

/** Whether a message that someone answers or edits is still as it was, as far as
 * a page can tell. The history has no gaps, so it would show one of its time.
 * Further up, or among the results of a search, a missing one counts as still
 * there. If it is not, the server refuses what is about it. */
export function unchanged(original: ChannelMessage, { query, page: { messages, hasOlder } }: Shown) {
  const now = messages.find(({ id }) => id === original.id);
  if (now) return now.revision === original.revision;
  return !onLatest(query) || (hasOlder && (messages[0]?.sentAt ?? Infinity) >= original.sentAt);
}

/** Plain, or replying to one revision of a message. The choice keeps that
 * message, because the history may let go of it while someone writes. A
 * replacement or a deletion that the page shows makes it unavailable, which
 * disables sending until canceled or reselected. */
export type ReplyChoice = { kind: 'plain' } | { kind: 'replying'; original: ChannelMessage };

export function replyTarget({ original: { id, revision } }: Extract<ReplyChoice, { kind: 'replying' }>): ReplyTarget {
  return { id, revision: revision! };
}

export function resolveReply(choice: ReplyChoice, chat: ChannelState) {
  return choice.kind === 'plain' || chat.kind !== 'page' || unchanged(choice.original, chat) ? choice : { kind: 'unavailable' as const };
}

/** An emoji that someone puts under a message, or takes back. */
export interface Wish { emoji: string; active: boolean }

/** Whether this message can get reactions. Those of an archive only show. */
export function takesReactions({ revision, reactions }: ChannelMessage) {
  return revision !== undefined && !!reactions;
}

/** The command for a wish. The reply brings the part of the page around the
 * message, if it is still on this page, so nothing near it is old after that. A
 * server that sends no `emojiReactions` closes the socket on `react`. It has one
 * reaction for each person, compares the revision, and knows only five of them by
 * their words. */
export function reactionCommand(at: Conversation, message: ChannelMessage, { emoji, active }: Wish, shown?: Shown): ReactionCommand | undefined {
  if (!takesReactions(message)) return;
  const place = shown?.page.messages.findIndex(({ id }) => id === message.id) ?? -1;
  const command = {
    groupId: at.groupId, channelId: at.channelId, messageId: message.id, active,
    before: place < 0 ? undefined : shown!.page.messages[place + 1 + partLimit / 2]?.id,
    query: place >= 0 && shown!.query.type === 'searchMessages' ? shown!.query.query : undefined,
  };
  if (message.emojiReactions) return { type: 'react', ...command, emoji };
  const reaction = (Object.keys(fiveReactions) as Reaction[]).find(word => fiveReactions[word] === emoji);
  return reaction && { type: 'setReaction', ...command, revision: message.revision!, reaction };
}
