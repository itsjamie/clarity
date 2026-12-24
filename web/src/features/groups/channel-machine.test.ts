import { backgroundRead, closeChannel, draftTransition, latestQuery, unreadRefresh, reactionCommand, chooseReply, resolveReply, channelAfter, editTransition, missedRefresh, searchTerm, validMessage, type ChannelState } from './channel-machine';
import { transition, type GroupsState, type LocalCommand } from './groups-machine';
import type { GroupResponse, GroupSnapshot } from '@/generated/protocol';

const group: GroupSnapshot = {
  id: 'g', name: 'Friends', members: [], bans: [], invites: [], showPresence: false,
  channels: [{ id: 'c', kind: 'text', name: 'general' }],
};
const ready: GroupsState = { kind: 'ready', groups: [group], notice: { kind: 'recovery', token: 'secret' } };
const history = { type: 'history', groupId: 'g', channelId: 'c' } as const;
const post = { ...history, type: 'postMessage', nonce: 'nonce', body: 'hello' } as const;
const page = { type: 'messages', groupId: 'g', channelId: 'c', messages: [], hasOlder: false } as const;
const closed: ChannelState = { kind: 'closed' };
const request = (command: typeof post | typeof history) => transition(ready, { kind: 'request', command, requestId: 2 });
const reply = (ack?: string): GroupResponse => ({
  requestId: 2, result: { type: 'ok', reply: { ...page, messages: [], ack } },
});

describe('channel messages', () => {
  it('leaves controls usable only while a read nobody asked for runs', () => {
    const open = channelAfter(closed, request(history), ready, reply());
    if (open.kind !== 'page') throw Error('Expected a page');
    const run = (command: LocalCommand) => transition(ready, { kind: 'request', command, requestId: 2 });
    const poll = run(open.query);
    for (const state of [poll, run({ type: 'list' }), run({ type: 'refreshVoice' })]) {
      expect(backgroundRead(state, open)).toBe(true);
      // One held command makes it the user's turn.
      expect(backgroundRead(transition(state, { kind: 'hold', command: post }), open)).toBe(false);
    }
    // Latest messages is a fresh query, and a retry leaves no page to keep.
    for (const state of [ready, run({ ...history }), run(post), run({ type: 'list', source: 'manual' })]) {
      expect(backgroundRead(state, open)).toBe(false);
    }
    expect(backgroundRead(poll, { kind: 'interrupted', query: open.query })).toBe(false);

    expect(closeChannel(open, ready)).toEqual(closed);
    expect(closeChannel(open, run({ type: 'list' }))).toEqual(closed);
    expect(closeChannel(open, run(post))).toBe(open);
    const retired = closeChannel(open, poll);
    expect(retired).toEqual({ kind: 'retired', requestId: 2 });
    expect(channelAfter(retired, poll, ready, reply())).toEqual(closed);
  });

  it('offers a held post that a lost socket never sent', () => {
    const poll = transition(request(history), { kind: 'hold', command: post });
    expect(channelAfter(closed, poll, { kind: 'failed', error: 'connection' })).toEqual({ kind: 'retry', post });
    expect(channelAfter(closed, poll, { kind: 'failed', error: 'accessChanged' })).toEqual(closed);
  });

  it('keeps the page through a busy background refresh and only then', () => {
    const open = channelAfter(closed, request(history), ready, reply());
    const failure = (error: 'unavailable' | 'rateLimited' | 'forbidden'): GroupResponse =>
      ({ requestId: 2, result: { type: 'error', error } });
    if (open.kind !== 'page') throw Error('Expected a page');
    const poll = transition(ready, { kind: 'request', command: open.query, requestId: 2 });
    for (const error of ['unavailable', 'rateLimited'] as const) {
      expect(channelAfter(open, poll, ready, failure(error))).toBe(open);
      // Latest messages is a fresh query for the same page.
      expect(missedRefresh(open, request({ ...history }), failure(error))).toBe(false);
      expect(missedRefresh(open, poll, { ...failure(error), requestId: 3 })).toBe(false);
    }
    expect(missedRefresh(open, poll, reply())).toBe(false);
    expect(channelAfter(open, poll, ready, failure('forbidden'))).toEqual(closed);
  });

  it('drops history on interrupted navigation and restores only the same composer on retry', () => {
    const sent = channelAfter(closed, request(post), ready, reply(post.nonce));
    for (const query of [history, { ...history, type: 'searchMessages', query: 'hello', before: 'cursor' }] as const) {
      const pending = transition(ready, { kind: 'request', command: query, requestId: 2 });
      const open = channelAfter(sent, pending, ready, reply());
      const navigate = transition(ready, { kind: 'request', command: { ...query }, requestId: 2 });
      const failure = (error: 'unavailable' | 'rateLimited' | 'forbidden'): GroupResponse =>
        ({ requestId: 2, result: { type: 'error', error } });
      const interrupted = channelAfter(open, navigate, ready, failure('unavailable'));
      expect(interrupted).toStrictEqual({ kind: 'interrupted', query, lastSent: post.nonce });
      expect(channelAfter(interrupted, pending, ready, failure('rateLimited'))).toEqual(interrupted);
      expect(channelAfter(interrupted, pending, ready, reply())).toEqual(open);
      expect(channelAfter(interrupted, pending, ready, failure('forbidden'))).toEqual(closed);
      expect(channelAfter(interrupted, ready, { kind: 'failed', error: 'connection' })).toEqual(closed);
      expect(channelAfter(interrupted, ready, { ...ready, groups: [] })).toEqual(closed);
      const blocked = { ...group, members: [{ code: 'peer', role: 'member' as const, blocked: true, online: false }] };
      expect(channelAfter(interrupted, ready, { ...ready, groups: [blocked] })).toEqual(closed);
      expect(channelAfter(closed, pending, ready, failure('unavailable'))).toEqual(closed);
      expect(unreadRefresh(interrupted, ready, ready)).toBeUndefined();
    }
  });

  it.each([
    { ...post, replyTo: { id: 'm', revision: 0 } },
    { ...history, type: 'setReaction', messageId: 'm', revision: 0, reaction: 'like', active: true },
    { ...history, type: 'markRead', through: 'm' },
    { ...history, type: 'editMessage', messageId: 'm', revision: 0, body: 'edit' },
    { ...history, type: 'deleteMessage', messageId: 'm', revision: 0 },
  ] as const)('keeps the page and composer when a $type targets a changed or deleted message', command => {
    const open = channelAfter(closed, request(post), ready, reply(post.nonce));
    const pending = transition(ready, { kind: 'request', command, requestId: 2 });
    const reject = (chat: ChannelState, error: 'notFound' | 'conflict' | 'forbidden') =>
      channelAfter(chat, pending, ready, { requestId: 2, result: { type: 'error', error } });
    for (const error of ['notFound', 'conflict'] as const) expect(reject(open, error)).toBe(open);
    expect(reject(open, 'forbidden')).toEqual(closed);
    if (command.type !== 'postMessage') return;
    const retry: ChannelState = { kind: 'retry', post: command };
    for (const error of ['notFound', 'conflict'] as const) expect(reject(retry, error)).toBe(retry);
  });

  it('keeps the composer and offers the latest page when a history or search cursor is deleted', () => {
    const sent = channelAfter(closed, request(post), ready, reply(post.nonce));
    const missing: GroupResponse = { requestId: 2, result: { type: 'error', error: 'notFound' } };
    const older = { ...history, before: 'cursor' };
    const search = { ...history, type: 'searchMessages', query: 'hello', before: 'cursor' } as const;
    for (const command of [older, search]) {
      const pending = transition(ready, { kind: 'request', command, requestId: 2 });
      // The first request for an older page and a later refresh of it.
      const reading = channelAfter(sent, pending, ready, reply());
      const interrupted = channelAfter({ kind: 'interrupted', query: command, lastSent: post.nonce }, pending, ready, missing);
      expect(interrupted).toStrictEqual({ kind: 'interrupted', query: history, lastSent: post.nonce });
      for (const chat of [sent, reading]) expect(channelAfter(chat, pending, ready, missing)).toStrictEqual(interrupted);
      expect(channelAfter(closed, pending, ready, missing)).toEqual(closed);
      if (interrupted.kind !== 'interrupted') throw Error('Expected interrupted history');
      const latest = transition(ready, { kind: 'request', command: interrupted.query, requestId: 2 });
      expect(channelAfter(interrupted, latest, ready, reply())).toMatchObject({ kind: 'page', lastSent: post.nonce });
      // Nothing at all to read means the channel is gone, not the cursor.
      expect(channelAfter(interrupted, latest, ready, missing)).toEqual(closed);
    }
  });

  it('discards delayed pages and send retries after a block or loss of channel access', () => {
    const blocked = { ...group, members: [{ code: 'peer', role: 'member' as const, blocked: true, online: false }] };
    const open = channelAfter(closed, request(history), ready, reply());
    for (const groups of [[blocked], [], [{ ...group, channels: [] }]]) {
      for (const command of [history, post]) {
        const pending = request(command);
        const push = (state: GroupsState, roster: GroupSnapshot[]) => transition(state, {
          kind: 'response', response: { requestId: 0, result: {
            type: 'ok', reply: { type: 'snapshot', groups: roster },
          } },
        });
        const changed = push(pending, groups);
        const restored = push(changed, [group]);
        for (const initial of [closed, open]) {
          const retired = channelAfter(initial, pending, changed);
          expect(retired).toEqual({ kind: 'retired', requestId: 2 });
          expect(channelAfter(retired, changed, restored)).toBe(retired);
          expect(channelAfter(retired, restored, ready, reply(command === post ? post.nonce : undefined))).toEqual(closed);
          expect(channelAfter(retired, changed, { kind: 'failed', error: 'connection' })).toEqual(closed);
        }
      }
    }
  });

  it('repositions on explicit latest but preserves the reading position through in-place updates', () => {
    const chat = channelAfter(closed, request(history), ready, reply());
    const explicit = { ...history };
    const latest = channelAfter(chat, request(explicit), ready, reply());
    if (latest.kind !== 'page') throw Error('Expected latest history');
    expect(latest.query).toBe(explicit);
    for (const command of [
      history,
      { ...history, type: 'markRead', through: 'm' },
      { ...history, type: 'editMessage', messageId: 'm', revision: 0, body: 'updated' },
      { ...history, type: 'deleteMessage', messageId: 'm', revision: 0 },
    ] as const) {
      const pending = transition(ready, { kind: 'request', requestId: 2, command });
      const refreshed = channelAfter(chat, pending, ready, reply());
      if (refreshed.kind !== 'page') throw Error('Expected refreshed history');
      expect(refreshed.query).toBe(history);
    }
  });

  it('refreshes stale unread markers after a linked read, even with older history', () => {
    const messages = ['a', 'b'].map(id => ({ id, author: 'friend', body: id, sentAt: 1, unread: true }));
    const chat: ChannelState = { kind: 'page', query: history, read: { kind: 'none' },
      page: { ...page, messages, hasOlder: true } };
    const roster = (unread: number): GroupsState => ({ ...ready,
      groups: [{ ...group, channels: [{ ...group.channels[0]!, unread }] }] });
    expect(unreadRefresh(chat, roster(2), roster(1))).toBe(history);
    expect(unreadRefresh(chat, roster(2), ready)).toBe(history);
    expect(unreadRefresh(chat, roster(3), roster(2))).toBeUndefined();
    expect(unreadRefresh(chat, request(history), ready)).toBeUndefined();
    expect(unreadRefresh({ ...chat, query: { ...history, before: 'old' } }, roster(2), ready)).toBeUndefined();
  });

  it('refreshes only idle latest history on rising or unaccounted unread messages', () => {
    const chat = channelAfter(closed, request(history), ready, reply());
    if (chat.kind !== 'page') throw Error('Expected open history');
    const pushed: GroupsState = { ...ready, groups: [{ ...group, channels: [{ ...group.channels[0]!, unread: 1 }] }] };
    expect(unreadRefresh(chat, ready, pushed)).toBe(chat.query);
    expect(unreadRefresh(chat, pushed, pushed)).toBe(chat.query);
    const visible = { id: 'm', body: 'game', author: 'other', sentAt: 1, unread: true };
    expect(unreadRefresh({ ...chat, page: { ...page, messages: [visible] } }, pushed, pushed)).toBeUndefined();
    expect(unreadRefresh(chat, pushed, ready)).toBeUndefined();
    expect(unreadRefresh(chat, request(post), pushed)).toBeUndefined();
    expect(unreadRefresh(chat, ready, request(post))).toBeUndefined();
    expect(unreadRefresh(chat, ready, { ...ready, groups: [] })).toBeUndefined();
    expect(unreadRefresh(closed, ready, pushed)).toBeUndefined();
    expect(unreadRefresh({ ...chat, query: { ...history, before: 'cursor' } }, ready, pushed)).toBeUndefined();
    expect(unreadRefresh({ ...chat, query: { ...history, type: 'searchMessages', query: 'game' } }, ready, pushed)).toBeUndefined();
  });

  it('rechecks edits on manual refresh even when the unread count stays unchanged', () => {
    const chat = channelAfter(closed, request(history), ready, reply());
    if (chat.kind !== 'page') throw Error('Expected open history');
    const manual = transition(ready, { kind: 'request', requestId: 7, command: { type: 'list', source: 'manual' } });
    expect(unreadRefresh(chat, manual, manual)).toBeUndefined();
    expect(unreadRefresh(chat, manual, ready)).toBe(chat.query);
    expect(unreadRefresh(chat, manual, { ...ready, groups: [] })).toBeUndefined();
    expect(unreadRefresh({ ...chat, query: { ...history, before: 'older' } }, manual, ready)).toBeUndefined();
    expect(unreadRefresh({ ...chat, query: { ...history, type: 'searchMessages', query: 'game' } }, manual, ready)).toBeUndefined();
  });

  it('catches unread changes on a solicited list without chaining more history reads', () => {
    const chat = channelAfter(closed, request(history), ready, reply());
    if (chat.kind !== 'page') throw Error('Expected open history');
    const listing = transition(ready, { kind: 'request', requestId: 7, command: { type: 'list' } });
    const groups = [{ ...group, channels: [{ ...group.channels[0]!, unread: 1 }] }];
    const next = transition(listing, { kind: 'response', response: {
      requestId: 7, result: { type: 'ok', reply: { type: 'snapshot', groups } },
    } });
    expect(unreadRefresh(chat, listing, next)).toBe(chat.query);
    expect(unreadRefresh(chat, listing, ready)).toBeUndefined();
    expect(unreadRefresh(chat, request(history), next)).toBeUndefined();
    expect(unreadRefresh(chat, listing, { ...ready, groups: [] })).toBeUndefined();
    expect(unreadRefresh({ ...chat, query: { ...history, before: 'older' } }, listing, next)).toBeUndefined();
  });

  it('rechecks a push held behind another command without chasing older unread history', () => {
    const chat = channelAfter(closed, request(history), ready, reply());
    if (chat.kind !== 'page') throw Error('Expected open history');
    const pending = transition(ready, { kind: 'request', requestId: 8, command: { type: 'listBlocks' } });
    const groups = [{ ...group, channels: [{ ...group.channels[0]!, unread: 2 }] }];
    const pushed = transition(pending, { kind: 'response', response: {
      requestId: 0, result: { type: 'ok', reply: { type: 'snapshot', groups } },
    } });
    const next = transition(pushed, { kind: 'response', response: {
      requestId: 8, result: { type: 'ok', reply: { type: 'blocks', codes: [] } },
    } });
    const message = { id: 'm', body: 'one', author: 'other', sentAt: 1, unread: true };
    const visible = { ...chat, page: { ...chat.page, messages: [message] } };
    expect(unreadRefresh(visible, pending, pushed)).toBeUndefined();
    expect(unreadRefresh(visible, pushed, next)).toBe(chat.query);
    expect(unreadRefresh({ ...visible, page: { ...visible.page, hasOlder: true } }, pushed, next)).toBeUndefined();
  });

  it('keeps the open chat when the server refuses a search term', () => {
    const invalid: GroupResponse = { requestId: 2, result: { type: 'error', error: 'invalid' } };
    const open = channelAfter(closed, transition(ready, { kind: 'request', command: history, requestId: 2 }), ready, reply());
    const search = { ...history, type: 'searchMessages', query: 'game' } as const;
    const searching = transition(ready, { kind: 'request', command: search, requestId: 2 });
    expect(channelAfter(open, searching, ready, invalid)).toBe(open);
    const reading = transition(ready, { kind: 'request', command: history, requestId: 2 });
    expect(channelAfter(open, reading, ready, invalid)).toEqual(closed);
  });

  it('searches pasted text without the control characters the server refuses', () => {
    expect(searchTerm(' foo\tbar\u0000 ')).toBe('foo bar');
    expect(searchTerm('\t \n')).toBe('');
  });

  it('retains search on refresh and never marks a filtered page read', () => {
    const command = { ...history, type: 'searchMessages', query: 'game' } as const;
    const pending = transition(ready, { kind: 'request', command, requestId: 2 });
    const result = channelAfter(closed, pending, ready, {
      requestId: 2, result: { type: 'ok', reply: { ...page, messages: [
        { id: 'm', body: 'game', author: 'other', sentAt: 1, unread: true },
      ] } },
    });
    expect(result).toMatchObject({ kind: 'page', query: command, read: { kind: 'none' } });
    expect(channelAfter(result, pending, ready, reply())).toMatchObject({ query: command });
  });

  it('retires an active DM and ignores its delayed history before explicitly opening the same-ID archive', () => {
    const active: GroupsState = { ...ready, groups: [{ ...group, direct: { state: 'active', peer: 'friend' } }] };
    const archived: GroupsState = { ...ready, groups: [{ ...group, direct: { state: 'archived', peer: 'friend' } }] };
    const pending = transition(active, { kind: 'request', requestId: 2, command: history });
    const open = channelAfter(closed, pending, active, reply());
    expect(channelAfter(open, active, archived)).toEqual(closed);
    expect(channelAfter({ kind: 'retry', post }, active, archived)).toEqual(closed);
    const pushed = transition(pending, { kind: 'response', response: { requestId: 0, result: {
      type: 'ok', reply: { type: 'snapshot', groups: archived.groups },
    } } });
    const retired = channelAfter(open, pending, pushed);
    expect(retired).toEqual({ kind: 'retired', requestId: 2 });
    expect(channelAfter(retired, pushed, pushed)).toBe(retired);
    expect(channelAfter(retired, pushed, archived, reply())).toEqual(closed);
    const reading = transition(archived, { kind: 'request', requestId: 2, command: history });
    expect(channelAfter(closed, reading, archived, reply())).toMatchObject({ kind: 'page', read: { kind: 'none' } });
    expect(transition(archived, { kind: 'request', requestId: 3, command: post })).toBe(archived);
    expect(transition(archived, { kind: 'request', requestId: 3, command: {
      ...history, type: 'markRead', through: 'm',
    } })).toBe(archived);
  });

  it('starts, changes and cancels an independent revision draft', () => {
    const reading = { kind: 'reading' } as const;
    const input = { kind: 'input', body: 'edited' } as const;
    const target = { id: 'm', revision: 0 };
    const page = [{ id: 'm', author: 'me', body: 'original', sentAt: 1, revision: 0 }];
    expect(editTransition(reading, input)).toBe(reading);
    const editing = editTransition(reading, { kind: 'edit', target, body: 'original' });
    expect(editing).toEqual({ kind: 'editing', target, body: 'original' });
    expect(editTransition(editing, input)).toEqual({ kind: 'editing', target, body: 'edited' });
    expect(editTransition(editing, { kind: 'edit', target: { id: 'n', revision: 0 }, body: 'other' })).toBe(editing);
    expect(editTransition(editing, { kind: 'cancel' })).toEqual(reading);
    expect(editTransition(reading, { kind: 'submit', page })).toBe(reading);
    const saving = editTransition(editing, { kind: 'submit', page });
    expect(saving).toEqual({ kind: 'saving', target, body: 'original', page });
    for (const event of [input, { kind: 'cancel' }, { kind: 'submit', page }] as const) {
      expect(editTransition(saving, event)).toBe(saving);
    }
    expect(editTransition(saving, { kind: 'settle', page, busy: true })).toBe(saving);
    expect(editTransition(saving, { kind: 'settle', page, busy: false })).toEqual(editing);
    expect(editTransition(saving, { kind: 'settle', page: [], busy: false })).toEqual(reading);
    // The read that a held save waited for is not its reply.
    const waited = editTransition(saving, { kind: 'settle', page: [], busy: true });
    expect(waited).toEqual({ ...saving, page: [] });
    if (waited.kind !== 'saving') throw Error('expected saving');
    expect(editTransition(waited, { kind: 'settle', page: waited.page, busy: false })).toEqual(editing);
  });

  it('keeps the text of an edit whose message changed or left the page', () => {
    const target = { id: 'm', revision: 0 };
    const message = { id: 'm', author: 'me', body: 'original', sentAt: 1, revision: 0 };
    const editing = { kind: 'editing', target, body: 'half done' } as const;
    const settle = (page?: typeof message[]) => editTransition(editing, { kind: 'settle', page, busy: false });
    expect(settle([{ ...message }])).toBe(editing);
    expect(settle()).toBe(editing);
    const retired = settle([]);
    expect(retired).toEqual({ kind: 'retired', body: 'half done' });
    expect(settle([{ ...message, revision: 1 }])).toEqual(retired);
    expect(settle([{ ...message, revision: 1, body: 'half done' }])).toEqual({ kind: 'reading' });
    expect(editTransition(retired, { kind: 'settle', page: [message], busy: false })).toBe(retired);
    expect(editTransition(retired, { kind: 'edit', target, body: 'x' })).toBe(retired);
    expect(editTransition(retired, { kind: 'cancel' })).toEqual({ kind: 'reading' });
  });

  it('retains the composer across a revision conflict and rejects a send acknowledgement for an edit', () => {
    const sent = channelAfter(closed, request(post), ready, reply(post.nonce));
    const command = { ...history, type: 'editMessage', messageId: 'm', body: 'edit', revision: 0 } as const;
    const pending = transition(ready, { kind: 'request', command, requestId: 2 });
    const response = { requestId: 2, result: { type: 'error', error: 'conflict' } } as const;
    const conflict = transition(pending, { kind: 'response', response });
    expect(conflict).toMatchObject({ kind: 'ready', notice: { kind: 'error', error: 'conflict' } });
    expect(channelAfter(sent, pending, conflict, response)).toBe(sent);
    expect(transition(pending, { kind: 'response', response: reply(post.nonce) })).toMatchObject({ kind: 'failed' });
    expect(channelAfter(sent, pending, ready, reply())).toMatchObject({ lastSent: post.nonce, query: history });
  });

  it('advances through the latest rendered tail once, preserves drafts and rearms for new arrivals', () => {
    const incoming = { id: 'm', author: 'peer', body: 'new', sentAt: 1, unread: true };
    const unseen: GroupResponse = { requestId: 2, result: { type: 'ok', reply: {
      ...page, messages: [incoming, { ...incoming, id: 'tail', unread: false }],
    } } };
    const older = transition(ready, { kind: 'request', command: { ...history, before: 'after' }, requestId: 2 });
    expect(channelAfter(closed, older, ready, unseen)).toMatchObject({ read: { kind: 'none' } });
    const badge = { ...ready, groups: [{ ...group, channels: group.channels.map(channel => ({ ...channel, unread: 4 })) }] };
    expect(channelAfter(closed, request(history), badge, {
      requestId: 2, result: { type: 'ok', reply: { ...page, hasOlder: true, messages: [{ ...incoming, unread: false }] } },
    })).toMatchObject({ read: { kind: 'manual', command: { through: 'm' } } });
    const sent = channelAfter(closed, request(post), ready, reply(post.nonce));
    const open = channelAfter(sent, request(history), ready, unseen);
    if (open.kind !== 'page' || open.read.kind !== 'available') throw new Error('expected marker');
    const command = open.read.command;
    expect(command).toEqual({ type: 'markRead', groupId: 'g', channelId: 'c', through: 'tail' });
    const pending = transition(ready, { kind: 'request', requestId: 2, command });
    const submitted = channelAfter(open, ready, pending);
    expect(submitted).toMatchObject({ read: { kind: 'submitted' } });
    expect(channelAfter(submitted, pending, ready, unseen)).toMatchObject({ read: { kind: 'submitted' } });
    expect(channelAfter(submitted, request(history), ready, unseen)).toMatchObject({ read: { kind: 'submitted' } });
    expect(channelAfter(submitted, pending, ready, {
      requestId: 2, result: { type: 'error', error: 'rateLimited' },
    })).toBe(submitted);
    expect(transition(pending, { kind: 'response', response: reply() })).toEqual(ready);
    expect(channelAfter(submitted, pending, ready, reply())).toMatchObject({ lastSent: post.nonce, read: { kind: 'none' } });
    expect(channelAfter(submitted, pending, ready, {
      requestId: 2, result: { type: 'ok', reply: { ...page, messages: [{ ...incoming, id: 'fresh' }] } },
    })).toMatchObject({ read: { kind: 'available', command: { through: 'fresh' } } });
  });

  it('limits bytes independently of visible character count and rejects controls', () => {
    expect(validMessage('a\nb\tc')).toBe(true);
    expect(validMessage(' \t')).toBe(false);
    expect(validMessage('a\u0000b')).toBe(false);
    expect(validMessage('é'.repeat(1536))).toBe(true);
    expect(validMessage('é'.repeat(1537))).toBe(false);
  });

  it('requires current text membership and preserves unrelated notices', () => {
    expect(transition(ready, { kind: 'request', command: { ...history, channelId: 'other' }, requestId: 2 })).toBe(ready);
    const pending = request(history);
    expect(transition(pending, { kind: 'response', response: reply() })).toEqual(ready);
    expect(channelAfter(closed, pending, ready, reply())).toMatchObject({ kind: 'page', query: history });
    expect(channelAfter(closed, pending, ready, { ...reply(), requestId: 1 })).toEqual(closed);
    expect(transition(pending, { kind: 'response', response: reply('bad') })).toMatchObject({ kind: 'failed' });
    expect(transition(request(post), { kind: 'response', response: reply() })).toMatchObject({ kind: 'failed' });
    expect(transition(ready, { kind: 'request', requestId: 3, command: post })).toMatchObject({ kind: 'pending' });
  });

  it('offers the original post after disconnect but discards it on lost membership, denial or block', () => {
    const pending = request(post);
    const retry = channelAfter(closed, pending, { kind: 'failed', error: 'connection' });
    expect(retry).toEqual({ kind: 'retry', post });
    expect(channelAfter(retry, ready, { kind: 'connecting' })).toEqual(retry);
    expect(channelAfter(retry, ready, { ...ready, groups: [] })).toEqual(closed);
    expect(channelAfter(retry, pending, { kind: 'failed', error: 'accessChanged' })).toEqual(closed);
    const block = transition(ready, { kind: 'request', requestId: 5, command: { type: 'block', code: 'other' } });
    expect(channelAfter(retry, ready, block)).toEqual(closed);
    const sent = channelAfter(retry, pending, ready, reply(post.nonce));
    expect(sent).toMatchObject({ kind: 'page', lastSent: post.nonce });
    expect(channelAfter(sent, request(history), ready, reply())).toMatchObject({ kind: 'page', lastSent: post.nonce });
    expect(channelAfter(sent, request(history), { ...ready, groups: [] }, reply())).toEqual(closed);
    const blocked = { ...group, members: [{ code: 'peer', role: 'member' as const, blocked: true, online: false }] };
    expect(channelAfter(sent, ready, { ...ready, groups: [blocked] })).toEqual(closed);
    const unavailable: GroupResponse = { requestId: 2, result: { type: 'error', error: 'unavailable' } };
    expect(channelAfter(sent, pending, ready, unavailable)).toEqual(retry);
    expect(channelAfter(sent, request(history), ready, unavailable))
      .toStrictEqual({ kind: 'interrupted', query: history, lastSent: post.nonce });
  });
});

it('pins reply selection to the visible revision and allows replacement or cancellation', () => {
  const message = { id: 'm', revision: 1, author: 'a', body: 'hello', sentAt: 1 };
  const plain = { kind: 'plain' } as const;
  const choice = chooseReply(plain, { kind: 'select', target: { id: 'm', revision: 1 } });
  expect(resolveReply(plain, [])).toEqual(plain);
  expect(resolveReply(choice, [message])).toMatchObject({ kind: 'replying', original: message });
  expect(resolveReply(choice, [])).toEqual({ kind: 'unavailable' });
  expect(resolveReply(choice, [{ ...message, revision: 2 }])).toEqual({ kind: 'unavailable' });
  const changed = chooseReply(choice, { kind: 'select', target: { id: 'm', revision: 2 } });
  expect(resolveReply(changed, [message])).toEqual({ kind: 'unavailable' });
  expect(chooseReply(changed, { kind: 'cancel' })).toEqual(plain);
  expect(resolveReply(choice, [message], 'sent')).toEqual(plain);
  const later = chooseReply(plain, { kind: 'select', target: { id: 'm', revision: 1 }, after: 'sent' });
  expect(resolveReply(later, [message], 'sent')).toMatchObject({ kind: 'replying' });
});

it('sets and removes only the chosen reaction and preserves a filtered history cursor', () => {
  const query = { ...history, type: 'searchMessages', query: 'test', before: 'older' } as const;
  const message = { id: 'id', author: 'a', body: 'test', sentAt: 1, revision: 2,
    reactions: [{ reaction: 'like' as const, count: 2, mine: true }] };
  expect(reactionCommand(query, { ...message, revision: undefined }, 'like')).toBeUndefined();
  expect(reactionCommand(query, { ...message, reactions: undefined }, 'like')).toBeUndefined();
  expect(reactionCommand(query, message, 'love')).toMatchObject({ active: true });
  const command = reactionCommand(query, message, 'like')!;
  expect(command).toMatchObject({ active: false, query: 'test', before: 'older', messageId: 'id', revision: 2 });
  const open = channelAfter(closed, transition(ready, { kind: 'request', requestId: 2, command: query }), ready, reply());
  const pending = transition(ready, { kind: 'request', requestId: 2, command });
  expect(channelAfter(open, pending, ready, reply())).toMatchObject({ kind: 'page', query, read: { kind: 'none' } });
  expect(channelAfter(open, pending, ready, { requestId: 2, result: { type: 'error', error: 'rateLimited' } })).toBe(open);
});

describe('composer draft', () => {
  const typed = draftTransition({ kind: 'writing', body: '' }, { kind: 'input', body: 'hello' });
  const sending = draftTransition(typed, { kind: 'submit', nonce: 'n' });
  const more = draftTransition(sending, { kind: 'input', body: 'and more' });

  it('empties the box on submit and keeps only newer text after the matching ack', () => {
    expect(sending).toEqual({ kind: 'sending', body: '', sent: 'hello', nonce: 'n' });
    expect(more).toEqual({ ...sending, body: 'and more' });
    expect(draftTransition(sending, { kind: 'submit', nonce: 'late' })).toBe(sending);
    for (const open of [true, false]) {
      expect(draftTransition(sending, { kind: 'settle', lastSent: 'n', open })).toEqual({ kind: 'writing', body: '' });
      expect(draftTransition(more, { kind: 'settle', lastSent: 'n', open })).toEqual({ kind: 'writing', body: 'and more' });
    }
  });

  it('waits while the post is open and ignores an ack for another post', () => {
    expect(draftTransition(more, { kind: 'settle', open: true })).toBe(more);
    expect(draftTransition(more, { kind: 'settle', lastSent: 'older', open: true })).toBe(more);
    expect(draftTransition(typed, { kind: 'settle', lastSent: 'n', open: false })).toBe(typed);
  });

  it('puts the text of a refused post back in front of newer text', () => {
    expect(draftTransition(sending, { kind: 'settle', open: false })).toEqual({ kind: 'writing', body: 'hello' });
    expect(draftTransition(more, { kind: 'settle', lastSent: 'older', open: false }))
      .toEqual({ kind: 'writing', body: 'hello\nand more' });
  });
});

it('refreshes for an upload only on the latest page of its channel', () => {
  const target = { groupId: 'g', channelId: 'c' };
  const latest = { type: 'history', ...target } as const;
  expect(latestQuery({ kind: 'interrupted', query: latest }, target)).toBe(latest);
  expect(latestQuery({ kind: 'interrupted', query: latest }, { ...target, channelId: 'd' })).toBeUndefined();
  expect(latestQuery({ kind: 'interrupted', query: { ...latest, before: 'm' } }, target)).toBeUndefined();
  expect(latestQuery({ kind: 'interrupted', query: { type: 'searchMessages', ...target, query: 'x' } }, target)).toBeUndefined();
  expect(latestQuery({ kind: 'retry', post: { type: 'postMessage', ...target, body: 'a', nonce: 'n' } }, target)).toBeUndefined();
  expect(latestQuery({ kind: 'closed' }, target)).toBeUndefined();
});
