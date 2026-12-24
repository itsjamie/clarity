import type { ChannelMessage, Reaction, ReplyTarget, GroupCommand, GroupReply, GroupResponse, GroupSnapshot } from '@/generated/protocol';
import type { GroupsState } from './groups-machine';

type Post = Extract<GroupCommand, { type: 'postMessage' }>;
type History = Extract<GroupCommand, { type: 'history' | 'searchMessages' }>;
type MarkRead = Extract<GroupCommand, { type: 'markRead' }>;
type Messages = Extract<GroupReply, { type: 'messages' }>;
type Change = Extract<GroupCommand, { type: 'editMessage' | 'deleteMessage' }>;
type ReactionCommand = Extract<GroupCommand, { type: 'setReaction' }>;
type ChannelCommand = ReactionCommand | History | Post | MarkRead | Change;

export function isChannelCommand(command: GroupCommand): command is ChannelCommand {
  return command.type === 'setReaction' || command.type === 'history' || command.type === 'searchMessages' || command.type === 'postMessage' || command.type === 'markRead' ||
    command.type === 'editMessage' || command.type === 'deleteMessage';
}

/** A conversation has one editor, which starts in reading. Edit pins an own
 * message revision and copies its body into an independent draft. Typing
 * changes only that draft, and cancel discards it. Submit freezes the draft
 * in saving with the page it was sent from. Settle runs on each render. A
 * page that arrives while still busy came from the read before the save. The
 * reply to a save brings another page and ends in reading. A refused save
 * leaves the page alone and returns to editing. An edited message that
 * changed or left the page enters retired, which keeps the text to copy
 * until cancel, unless the message already reads as intended. No draft is
 * automatically replayed. Closing the conversation drops the editor. */
export type Editor = { kind: 'reading' } | { kind: 'retired'; body: string } |
  { kind: 'editing'; target: ReplyTarget; body: string } |
  { kind: 'saving'; target: ReplyTarget; body: string; page: ChannelMessage[] };
export type EditorEvent = { kind: 'edit'; target: ReplyTarget; body: string } | { kind: 'input'; body: string } |
  { kind: 'cancel' } | { kind: 'submit'; page: ChannelMessage[] } |
  { kind: 'settle'; page?: ChannelMessage[]; busy: boolean };

export function editTransition(state: Editor, event: EditorEvent): Editor {
  switch (event.kind) {
    case 'edit': return state.kind === 'reading' ? { kind: 'editing', target: event.target, body: event.body } : state;
    case 'input': return state.kind === 'editing' ? { ...state, body: event.body } : state;
    case 'submit': return state.kind === 'editing' ? { ...state, kind: 'saving', page: event.page } : state;
    case 'settle': {
      const { page } = event;
      if (!page || state.kind === 'reading' || state.kind === 'retired') return state;
      const { target, body } = state;
      if (state.kind === 'saving') {
        if (event.busy) return page === state.page ? state : { ...state, page };
        return page === state.page ? { kind: 'editing', target, body } : { kind: 'reading' };
      }
      const message = page.find(m => m.id === target.id);
      if (message?.revision === target.revision) return state;
      return message?.body === body ? { kind: 'reading' } : { kind: 'retired', body };
    }
    case 'cancel': return state.kind === 'saving' ? state : { kind: 'reading' };
  }
}

/** Older, empty or fully read pages have no target. Latest unread pages
 * offer one automatic advance through the rendered tail. An attempt leaves
 * only manual retry until a newer tail arrives or the view is retired.
 * Polls for the same tail cannot create an automatic write loop. Unread
 * messages beyond the page only offer manual advancement. */
type ReadMarker = { kind: 'none' } | { kind: 'available' | 'manual' | 'submitted'; command: MarkRead };

function marker(chat: ChannelState, page: Messages, query: History, groups: GroupSnapshot[]): ReadMarker {
  const tail = page.messages.at(-1);
  if (query.type === 'searchMessages' || query.before !== undefined || !tail ||
      groups.some(group => group.id === page.groupId && group.direct?.state === 'archived')) return { kind: 'none' };
  const { groupId, channelId } = page;
  const command = { type: 'markRead', groupId, channelId, through: tail.id } as const;
  const submitted = chat.kind === 'page' && chat.read.kind === 'submitted' && chat.read.command.through === tail.id &&
    chat.query.channelId === channelId && chat.query.groupId === groupId;
  if (!page.messages.some(message => message.unread)) {
    const count = groups.find(group => group.id === groupId)?.channels.find(channel => channel.id === channelId)?.unread;
    return page.hasOlder && count && !submitted ? { kind: 'manual', command } : { kind: 'none' };
  }
  if (submitted) return chat.read;
  return { kind: 'available', command };
}

/**
 * Closed has no private data. A matching history or send reply opens one page.
 * A refresh replaces that page. Successful sends, edits and deletes move
 * to latest. Stale edits retain the composer until the new page arrives. Only the
 * last confirmed nonce clears the composer text and its reply. Interrupted sends retain just the
 * original post for explicit retry on the same account after reauthorization.
 * Close, policy denial, removal and blocks discard the page and any retry.
 * A new block, lost text access or direct-state change retires a pending
 * channel request even during initial load. Retired holds only its ID until
 * the response drains or the socket closes. Restoring access cannot revive it.
 * A reaction refreshes its source page without consuming a draft or changing filters.
 * Search pages retain the filter during refresh and pagination and never mark read.
 * Query identity anchors the scroll position. Explicit navigation supplies a
 * fresh query, while polling and in-place updates retain the current query.
 * A transient failure of a background refresh keeps the page, with any open
 * message editor, for the next poll. One of a navigation enters interrupted. Only
 * the requested query and composer key survive. Explicit retry restores the page or
 * stays interrupted. A history or search cursor that no longer exists also
 * enters interrupted, retrying the latest page instead. A read without a
 * cursor that finds nothing means the channel itself is gone.
 * A rejected write other than a denial changes nothing here, so the draft
 * survives when its reply target, reaction or read tail changed or vanished.
 * An explicit retry rejected this way stays in retry with the original post.
 * Access loss, disconnect or denial discards the draft.
 * Only an explicit history request can open the read-only archive.
 * An idle latest page requests history on new or unaccounted unread messages,
 * or when a linked read leaves more visible unread posts than the shared count,
 * after a roster push or a completed non-channel command. A channel reply
 * never triggers another read. Manual roster refresh also rereads the
 * latest page for edits with unchanged counts. Pending requests keep
 * exclusive socket use.
 * The parent socket machine owns request serialization and expiry.
 */
export type ChannelState =
  | { kind: 'closed' }
  | { kind: 'retired'; requestId: number }
  | { kind: 'page'; page: Messages; query: History; lastSent?: string; read: ReadMarker }
  | { kind: 'interrupted'; query: History; lastSent?: string }
  | { kind: 'retry'; post: Post };

export function activeConversation(chat: ChannelState) {
  if (chat.kind === 'closed' || chat.kind === 'retired') return;
  return chat.kind === 'retry' ? chat.post : chat.query;
}

/** The query of a readable latest page. Older pages, searches and an
 * unconfirmed post keep their place until the user moves on. */
export function latestQuery(chat: ChannelState, target: { groupId: string; channelId: string }) {
  if ((chat.kind === 'page' || chat.kind === 'interrupted') && chat.query.type === 'history' &&
      chat.query.before === undefined && chat.query.groupId === target.groupId &&
      chat.query.channelId === target.channelId) return chat.query;
}

// Called after channelAfter has applied access changes. Never replace an
// older page, interrupt a command or replay a draft to catch up on unread.
export function unreadRefresh(chat: ChannelState, prior: GroupsState, next: GroupsState) {
  if (chat.kind !== 'page' || chat.query.type !== 'history' || chat.query.before !== undefined ||
      next.kind !== 'ready' || !canRead(next.groups, chat.query)) return;
  if (prior.kind !== 'ready' && (prior.kind !== 'pending' || isChannelCommand(prior.command))) return;
  if (prior.kind === 'pending' && prior.command.type === 'list' &&
      'source' in prior.command && prior.command.source === 'manual') return chat.query;
  const { groupId, channelId } = chat.query;
  const unread = (groups: GroupSnapshot[]) => groups.find(group => group.id === groupId)
    ?.channels.find(channel => channel.id === channelId)?.unread ?? 0;
  const count = unread(next.groups);
  // A push during a command already updated prior.groups. Compare with
  // the page too, but don't chase unread messages on older pages.
  const visible = chat.page.messages.filter(m => m.unread).length;
  if (count < visible || count > unread(prior.groups) ||
      (count > visible && (!visible || !chat.page.hasOlder))) return chat.query;
}

export function canRead(groups: GroupSnapshot[], target: ChannelCommand) {
  return groups.some(group => group.id === target.groupId && (!group.direct || group.direct.state === 'active' ||
      (group.direct.state === 'archived' && (target.type === 'history' || target.type === 'searchMessages'))) &&
    group.channels.some(channel => channel.id === target.channelId && channel.kind === 'text'));
}

export function matchesPage(command: ChannelCommand, reply: GroupReply): reply is Messages {
  return reply.type === 'messages' && reply.channelId === command.channelId &&
    reply.groupId === command.groupId && reply.messages.length <= 30 &&
    (command.type === 'postMessage' ? reply.ack === command.nonce : reply.ack === undefined);
}

function accessChanged(before: GroupSnapshot[], after: GroupSnapshot[], target: ChannelCommand) {
  const previous = before.find(group => group.id === target.groupId);
  const current = after.find(group => group.id === target.groupId);
  return !canRead(after, target) || previous?.direct?.state !== current?.direct?.state ||
    current?.members.some(member => member.blocked && !previous?.members.some(old => old.code === member.code && old.blocked));
}

/** A poll or unread refresh reuses the page's own query. When the server is
 * busy it changes nothing, and the next poll tries again. */
export function missedRefresh(chat: ChannelState, prior: GroupsState, response?: GroupResponse) {
  return chat.kind === 'page' && prior.kind === 'pending' && prior.command === chat.query &&
    response?.requestId === prior.requestId && response.result.type === 'error' &&
    (response.result.error === 'unavailable' || response.result.error === 'rateLimited');
}

/** Reads and markers that nobody asked for. Controls stay usable, and the
 * socket holds one command chosen meanwhile. Holding one ends that. */
export function backgroundRead(state: GroupsState, chat: ChannelState) {
  if (state.kind !== 'pending' || state.held) return false;
  const { command } = state;
  return command.type === 'refreshVoice' || command.type === 'markRead' ||
    (command.type === 'list' && !('source' in command)) || (chat.kind === 'page' && command === chat.query);
}

/** Closing during a request leaves only its ID, so the reply cannot reopen it. */
export function closeChannel(chat: ChannelState, state: GroupsState): ChannelState {
  if (state.kind === 'ready') return { kind: 'closed' };
  if (!backgroundRead(state, chat) || state.kind !== 'pending') return chat;
  return isChannelCommand(state.command) ? { kind: 'retired', requestId: state.requestId } : { kind: 'closed' };
}

export function channelAfter(chat: ChannelState, prior: GroupsState, next: GroupsState,
  response?: GroupResponse): ChannelState {
  const closed = { kind: 'closed' } as const;
  if (chat.kind === 'retired') return next.kind === 'pending' && next.requestId === chat.requestId ? chat : closed;
  if (next.kind === 'failed') {
    if (next.error !== 'connection') return closed;
    const post = prior.kind === 'pending' ? prior.held ?? prior.command : undefined;
    if (prior.kind === 'pending' && post?.type === 'postMessage' && canRead(prior.groups, post)) {
      return { kind: 'retry', post };
    }
    return chat.kind === 'retry' ? chat : closed;
  }
  if (next.kind === 'recovered') return closed;
  if (next.kind !== 'ready' && next.kind !== 'pending') return chat.kind === 'retry' ? chat : closed;
  if (next.kind === 'pending' && next.command.type === 'block') return closed;
  const target = activeConversation(chat);
  if (next.kind === 'pending' && (next.command.type === 'endDirect' || next.command.type === 'eraseArchive') &&
      target?.groupId === next.command.id) return closed;
  if (prior.kind === 'pending' && next.kind === 'pending' && isChannelCommand(prior.command) &&
      accessChanged(prior.groups, next.groups, prior.command)) {
    return { kind: 'retired', requestId: prior.requestId };
  }
  if (target && (prior.kind === 'ready' || prior.kind === 'pending') && prior.groups !== next.groups) {
    if (accessChanged(prior.groups, next.groups, target)) return closed;
  }
  if (next.kind === 'pending' && next.command.type === 'markRead' && chat.kind === 'page' &&
      chat.read.kind !== 'none' && chat.read.command === next.command) {
    return { ...chat, read: { kind: 'submitted', command: next.command } };
  }
  if (prior.kind === 'pending' && next.kind === 'ready' && response?.requestId === prior.requestId) {
    const { command } = prior;
    const { result } = response;
    if (isChannelCommand(command)) {
      if (!canRead(next.groups, command)) return closed;
      if (result.type === 'error') {
        if (result.error === 'forbidden') return closed;
        if (missedRefresh(chat, prior, response)) return chat;
        const transient = result.error === 'unavailable' || result.error === 'rateLimited';
        if (command.type !== 'history' && command.type !== 'searchMessages') {
          return transient && command.type === 'postMessage' ? { kind: 'retry', post: command } : chat;
        }
        if (chat.kind !== 'page' && chat.kind !== 'interrupted') return closed;
        // The server refused the search terms, not the channel.
        if (result.error === 'invalid' && command.type === 'searchMessages') return chat;
        if (transient) return { kind: 'interrupted', query: command, lastSent: chat.lastSent };
        // Someone deleted the message this page was read from.
        if (result.error === 'notFound' && command.before !== undefined) {
          const { groupId, channelId } = command;
          return { kind: 'interrupted', query: { type: 'history', groupId, channelId }, lastSent: chat.lastSent };
        }
        return closed;
      }
      if (!matchesPage(command, result.reply)) return closed;
      const { groupId, channelId } = command;
      let query: History;
      if (command.type === 'history' || command.type === 'searchMessages') {
        query = command;
      } else if (chat.kind === 'page' && chat.query.groupId === groupId && chat.query.channelId === channelId &&
          (command.type === 'setReaction' || (command.type !== 'postMessage' &&
            chat.query.type === 'history' && chat.query.before === undefined))) {
        query = chat.query;
      } else {
        query = { type: 'history', groupId, channelId };
      }
      return {
        kind: 'page', page: result.reply, query, read: marker(chat, result.reply, query, next.groups),
        lastSent: command.type === 'postMessage' ? command.nonce :
          chat.kind === 'page' || chat.kind === 'interrupted' ? chat.lastSent : undefined,
      };
    }
  }
  return !target || canRead(next.groups, target) ? chat : closed;
}

/** The server rejects control characters in a search. Pasted text can hold
 * tabs, so treat them as spaces. An empty term is not a search. */
export function searchTerm(input: string) {
  return input.replace(/\p{Cc}+/gu, ' ').trim();
}

export function messageTooLong(body: string) {
  return new TextEncoder().encode(body).length > 3072;
}

export function validMessage(body: string) {
  return !!body.trim() && !messageTooLong(body) &&
    !Array.from(body).some(char => char !== '\n' && char !== '\t' && /\p{Cc}/u.test(char));
}

/** Plain and replying accept select or cancel. Selection pins only an ID
 * and revision. Resolve against this page on each render. Missing or changed
 * targets disable sending until canceled or reselected. A selection holds the
 * last confirmed nonce it was made after, so the next ack retires it. Close
 * retires the whole composer. There is no terminal state. */
export type ReplyChoice = { kind: 'plain' } | { kind: 'replying'; target: ReplyTarget; after?: string };
export function chooseReply(_state: ReplyChoice, event: { kind: 'cancel' } |
  { kind: 'select'; target: ReplyTarget; after?: string }): ReplyChoice {
  return event.kind === 'cancel' ? { kind: 'plain' } : { kind: 'replying', target: event.target, after: event.after };
}

/** Body is always the text in the box. Submit moves it to sent and empties the
 * box, so typing can go on without repeating it. Settle runs on each render.
 * The matching ack returns to writing and keeps what was typed since. While a
 * request or an unconfirmed post is open, sending waits. If neither is, the
 * post was refused, and its text returns in front of the newer text. */
export type Draft = { kind: 'writing'; body: string } | { kind: 'sending'; body: string; sent: string; nonce: string };
export function draftTransition(draft: Draft, event: { kind: 'input'; body: string } |
  { kind: 'submit'; nonce: string } | { kind: 'settle'; lastSent?: string; open: boolean }): Draft {
  switch (event.kind) {
    case 'input': return { ...draft, body: event.body };
    case 'submit': return draft.kind === 'sending' ? draft
      : { kind: 'sending', body: '', sent: draft.body, nonce: event.nonce };
    case 'settle':
      if (draft.kind === 'writing') return draft;
      if (draft.nonce === event.lastSent) return { kind: 'writing', body: draft.body };
      if (event.open) return draft;
      return { kind: 'writing', body: draft.body ? draft.sent + '\n' + draft.body : draft.sent };
  }
}

export function resolveReply(choice: ReplyChoice, messages: ChannelMessage[], lastSent?: string) {
  if (choice.kind === 'plain' || choice.after !== lastSent) return { kind: 'plain' as const };
  const original = messages.find(m => m.id === choice.target.id && m.revision === choice.target.revision);
  return original ? { ...choice, original } : { kind: 'unavailable' as const };
}

/** Derive an explicit set or remove from the confirmed revision. An old
 * control cannot act on a different message or a replacement revision. */
export function reactionCommand(query: History, message: ChannelMessage, reaction: Reaction): ReactionCommand | undefined {
  if (message.revision === undefined || !message.reactions) return;
  return {
    type: 'setReaction', groupId: query.groupId, channelId: query.channelId, before: query.before,
    query: query.type === 'searchMessages' ? query.query : undefined,
    messageId: message.id, revision: message.revision, reaction,
    active: !message.reactions.some(item => item.mine && item.reaction === reaction),
  };
}
