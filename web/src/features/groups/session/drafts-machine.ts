import type { ChannelMessage, GroupError } from '@/generated/protocol';
import { conversationKey, conversationOf, resolveReply, unchanged, type Conversation, type Post, type ReplyChoice, type Shown } from './channel-machine';
import { canRetry, type Outcome } from './command-outcome';
import { chooseFile, type PickEvent, type Selection } from './file-machine';

/** A conversation has one editor, which starts in reading. Edit pins an own
 * message as it is, and copies its body into an independent draft. It also
 * replaces an edit in which nothing was typed, and no other. Typing
 * changes only that draft, and cancel discards it. Typed is what the text field
 * shows, with the names of people, and body is the same for the server, with
 * their friend codes. Submit freezes the draft
 * in saving until the outcome of its own command: done ends in reading, and
 * anything else returns to editing with the reason. A page with another
 * revision of the message, or without it where it would be, enters retired,
 * which keeps the text to copy until cancel, unless the message already reads
 * as intended. The results of a search, and a history that begins after the
 * message, tell nothing about it. No draft is automatically replayed. */
export type Editor =
  | { kind: 'reading' }
  | { kind: 'editing'; original: ChannelMessage; typed: string; body: string; failure?: Failure }
  | { kind: 'saving'; original: ChannelMessage; typed: string; body: string }
  | { kind: 'retired'; typed: string };

type Failure = Exclude<Outcome, { kind: 'done' }>;

/** A post that left the composer, what was typed for it, when it left, in
 * seconds, and what it answers. Nobody typed a GIF.
 * It stays visible until the server confirms it. An unsent one keeps its nonce,
 * so sending it again cannot repeat a message that did arrive. */
export type Outgoing =
  | { kind: 'sending'; post: Post; typed?: string; at: number; reply: ReplyChoice }
  | { kind: 'unsent'; post: Post; typed?: string; at: number; reply: ReplyChoice; failure: Failure };

/**
 * What someone wrote in one conversation and has not finished: the text in
 * the composer with its reply, a file to share, posts on their way, and an open
 * message editor. The text has the names of people where a post has their
 * friend codes. A page that invalidates the reply leaves the text and
 * attachment in place. A search or a return to the conversation cannot
 * undo that invalidation.
 * Submit moves the text and the reply into the outbox and empties the composer,
 * so typing can go on. A GIF, a voice message and a video take only the reply
 * along. Canceling an upload brings back its reply, including any invalidation
 * during the upload, unless there is a newer reply. The outcome of a post removes it when it is
 * done. If trying again can help, it waits in the outbox for that. Any other
 * refusal puts its text back in front of newer text and explains it in refusal,
 * which the next change to the text clears. A GIF has no text, so it waits with
 * the reason until discard. A change to the text also clears what is left to
 * say about a file that was shared or turned down.
 */
export interface Draft {
  body: string;
  reply: ReplyChoice;
  refusal?: GroupError | 'stale';
  file: Selection;
  /** What the file on its way answers. */
  fileReply?: ReplyChoice;
  outbox: readonly Outgoing[];
  editor: Editor;
}

/** Drafts live in memory, by conversation. Moving around never touches them.
 * One goes when access to its conversation changes, which includes blocking
 * someone in it. A recording of the screen that waited in it comes back to the
 * look. That compares each confirmed roster with the one before it,
 * also when the connection between them failed or was refused. All of them go
 * with the account or the identity. No terminal state. */
export type Drafts = Readonly<Record<string, Draft>>;

export const emptyDraft: Draft = {
  body: '', reply: { kind: 'plain' }, file: { kind: 'empty' }, outbox: [], editor: { kind: 'reading' },
};

export function draftOf(drafts: Drafts, at: Conversation) {
  return drafts[conversationKey(at)] ?? emptyDraft;
}

export type EditorEvent =
  | { kind: 'edit'; original: ChannelMessage; typed: string }
  | { kind: 'input'; typed: string; body: string }
  | { kind: 'cancel' | 'submit' }
  | { kind: 'settle'; original: ChannelMessage; outcome: Outcome }
  | { kind: 'page'; shown: Shown };

export type DraftEvent =
  | { kind: 'input'; body: string }
  | { kind: 'reply'; choice: ReplyChoice }
  | { kind: 'page'; shown: Shown }
  | { kind: 'submit' | 'gif'; post: Post; at: number }
  | { kind: 'again' | 'discard'; nonce: string }
  | { kind: 'sent'; nonce: string; outcome: Outcome }
  | { kind: 'file'; event: PickEvent }
  | { kind: 'editor'; event: Exclude<EditorEvent, { kind: 'page' }> };

const reading = { kind: 'reading' } as const;

/** Whether another message can be edited without losing anything. */
export function canEdit(editor: Editor) {
  return editor.kind === 'reading' || (editor.kind === 'editing' && editor.body === editor.original.body);
}

export function editTransition(state: Editor, event: EditorEvent): Editor {
  switch (event.kind) {
    case 'edit': return canEdit(state) ? { kind: 'editing', original: event.original, typed: event.typed, body: event.original.body } : state;
    case 'input': return state.kind === 'editing' ? { kind: 'editing', original: state.original, typed: event.typed, body: event.body } : state;
    case 'submit': return state.kind === 'editing' ? { kind: 'saving', original: state.original, typed: state.typed, body: state.body } : state;
    case 'cancel': return state.kind === 'saving' || state.kind === 'reading' ? state : reading;
    case 'settle': {
      const { original, outcome } = event;
      if (state.kind !== 'saving' || state.original !== original) return state;
      return outcome.kind === 'done' ? reading : { ...state, kind: 'editing', failure: outcome };
    }
    case 'page': {
      if (state.kind !== 'editing' || unchanged(state.original, event.shown)) return state;
      const now = event.shown.page.messages.find(({ id }) => id === state.original.id);
      return now?.body === state.body ? reading : { kind: 'retired', typed: state.typed };
    }
  }
}

export function draftTransition(draft: Draft, event: DraftEvent): Draft {
  switch (event.kind) {
    case 'input': {
      const told = draft.file.kind === 'sent' || draft.file.kind === 'invalid';
      return { ...unrefused(draft), body: event.body, ...(told && { file: { kind: 'empty' } }) };
    }
    case 'reply':
      return { ...draft, reply: event.choice };
    case 'page': {
      const editor = editTransition(draft.editor, event);
      const reply = resolveReply(draft.reply, event.shown);
      const fileReply = draft.fileReply && resolveReply(draft.fileReply, event.shown);
      if (editor === draft.editor && reply === draft.reply && fileReply === draft.fileReply) return draft;
      return { ...draft, editor, reply, ...(fileReply && { fileReply }) };
    }
    case 'submit': case 'gif': {
      const { post, at } = event;
      const { reply, body: typed } = draft;
      const next: Draft = { ...draft, reply: { kind: 'plain' }, outbox: [...draft.outbox, { kind: 'sending', post, at, reply, ...(event.kind === 'submit' && { typed }) }] };
      return event.kind === 'gif' ? next : { ...unrefused(next), body: '' };
    }
    case 'again':
      return replace(draft, event.nonce, 'unsent', ({ post, typed, at, reply }) => ({ kind: 'sending', post, typed, at, reply }));
    case 'discard':
      return replace(draft, event.nonce, 'unsent', () => undefined);
    case 'sent': {
      const { nonce, outcome } = event;
      if (outcome.kind === 'done') return replace(draft, nonce, 'sending', () => undefined);
      const item = draft.outbox.find(item => item.kind === 'sending' && item.post.nonce === nonce);
      if (!item) return draft;
      const { typed, reply } = item;
      if (typed === undefined || canRetry(outcome)) return replace(draft, nonce, 'sending', item => ({ ...item, kind: 'unsent', failure: outcome }));
      return {
        ...replace(draft, nonce, 'sending', () => undefined),
        body: draft.body ? typed + '\n' + draft.body : typed,
        reply: draft.reply.kind === 'plain' ? reply : draft.reply,
        refusal: outcome.kind === 'refused' ? outcome.error : 'stale',
      };
    }
    case 'file': {
      const file = chooseFile(draft.file, event.event);
      if (file === draft.file) return draft;
      const { fileReply, ...rest } = draft;
      const { reply } = draft;
      if (file.kind === 'sending' || file.kind === 'retry') {
        // Another try has it already, and a newer reply is for the text.
        return { ...draft, file, ...(file.replyTo && !fileReply && { reply: { kind: 'plain' }, fileReply: reply }) };
      }
      const back = fileReply && file.kind !== 'sent' && reply.kind === 'plain';
      return { ...rest, file, reply: back ? fileReply : reply };
    }
    case 'editor': {
      const editor = editTransition(draft.editor, event.event);
      return editor === draft.editor ? draft : { ...draft, editor };
    }
  }
}

function unrefused(draft: Draft): Draft {
  const rest = { ...draft };
  delete rest.refusal;
  return rest;
}

function replace(draft: Draft, nonce: string, kind: Outgoing['kind'], change: (item: Outgoing) => Outgoing | undefined): Draft {
  if (!draft.outbox.some(item => item.kind === kind && item.post.nonce === nonce)) return draft;
  return { ...draft, outbox: draft.outbox.flatMap(item => {
    if (item.kind !== kind || item.post.nonce !== nonce) return [item];
    const next = change(item);
    return next ? [next] : [];
  }) };
}

/** Applies a change to one conversation. A draft with nothing in it is not
 * kept. */
export function draftsAfter(drafts: Drafts, at: Conversation, event: DraftEvent): Drafts {
  const key = conversationKey(at);
  const draft = drafts[key] ?? emptyDraft;
  const next = draftTransition(draft, event);
  if (next === draft) return drafts;
  const kept = { ...drafts, [key]: next };
  if (blank(next)) delete kept[key];
  return kept;
}

function blank(draft: Draft) {
  return !draft.body && draft.reply.kind === 'plain' && !draft.refusal && draft.file.kind === 'empty' &&
    draft.outbox.length === 0 && draft.editor.kind === 'reading';
}

/** Keeps only the drafts whose conversation passes. */
export function retainDrafts(drafts: Drafts, keep: (at: Conversation) => boolean): Drafts {
  const kept = Object.entries(drafts).filter(([key]) => keep(conversationOf(key)));
  return kept.length === Object.keys(drafts).length ? drafts : Object.fromEntries(kept);
}

/** The recordings of the screen in drafts that did not stay. They exist nowhere
 * else, so whoever made one can still save it. */
export function recordingsLost(before: Drafts, after: Drafts) {
  return Object.entries(before).flatMap(([key, { file }]) =>
    !(key in after) && 'media' in file && file.media?.recorded && file.media.kind === 'video' ? [{ at: conversationOf(key), file }] : []);
}
