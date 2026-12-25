import type { GroupResponse, GroupSnapshot } from '@/generated/protocol';
import type { ChannelMessage } from '@/generated/protocol';
import { accessChanged, channelAfter, channelTransition, hasPlace, keptAfter, keptPage, messageRoom, opensItself, reactionCommand, replyTarget, resolveReply, searchTerm, unreadRefresh, validMessage, wantedRead, type ChannelState, type Read } from './channel-machine';
import { transition, type GroupsState, type LocalCommand } from './groups-machine';

const group: GroupSnapshot = {
  id: 'g', name: 'Friends', members: [], bans: [], invites: [], showPresence: false,
  channels: [{ id: 'c', kind: 'text', name: 'general' }],
};
const blocked = { ...group, members: [{ code: 'peer', role: 'member' as const, blocked: true, online: false }] };
const ready = { kind: 'ready', groups: [group], notice: { kind: 'recovery', token: 'secret' } } satisfies GroupsState;
const target = { groupId: 'g', channelId: 'c' };
const history: Read = { type: 'history', ...target };
const search: Read = { ...target, type: 'searchMessages', query: 'hello' };
const post = { ...target, type: 'postMessage', nonce: 'nonce', body: 'hello' } as const;
const page = { type: 'messages', ...target, messages: [], hasOlder: false } as const;
const closed: ChannelState = { kind: 'closed' };
const lost: GroupsState = { kind: 'failed', error: 'connection' };

type Code = Extract<GroupResponse['result'], { type: 'error' }>['error'];
const request = (command: LocalCommand, state: GroupsState = ready) => transition(state, { kind: 'request', command, requestId: 2 });
const reply = (messages: unknown[] = [], ack?: string, more = {}): GroupResponse => ({
  requestId: 2, result: { type: 'ok', reply: { ...page, ...more, messages, ack } },
} as GroupResponse);
const failure = (error: Code): GroupResponse => ({ requestId: 2, result: { type: 'error', error } });
const groupsOf = (state: GroupsState) => state.kind === 'ready' || state.kind === 'pending' ? state.groups : [];
const step = (chat: ChannelState, prior: GroupsState, next: GroupsState, response?: GroupResponse) =>
  channelAfter(chat, { prior, next, response, before: groupsOf(prior) });
/** Runs one command to its reply. */
const run = (chat: ChannelState, command: LocalCommand, response = reply(), state: GroupsState = ready) => {
  const pending = request(command, state);
  if (pending.kind !== 'pending') throw Error('The command was not accepted');
  return step(step(chat, state, pending), pending, state, response);
};
const push = (state: GroupsState, groups: GroupSnapshot[]) => transition(state, {
  kind: 'response', response: { requestId: 0, result: { type: 'ok', reply: { type: 'snapshot', groups } } },
});
const load = (chat: ChannelState, response = reply(), state: GroupsState = ready) => run(chat, wantedRead(chat)!, response, state);
type Page = Extract<ChannelState, { kind: 'page' }>;
const pageOf = (chat: ChannelState): Page => {
  if (chat.kind !== 'page') throw Error('Expected a page');
  return chat;
};
const opened = (messages: ChannelMessage[] = [], hasOlder = false) =>
  pageOf(load(channelTransition(closed, { kind: 'open', target }), reply(messages, undefined, { hasOlder })));
const turn = (query: Read) => channelTransition(opened(), { kind: 'turn', query });
/** Messages with these numbers, oldest first. */
const numbered = (from: number, to: number, more: Partial<ChannelMessage> = {}) => Array.from({ length: to - from + 1 }, (_, index): ChannelMessage =>
  ({ id: 'm' + (from + index), author: 'friend', body: 'Text', sentAt: from + index, revision: 0, reactions: [], ...more }));
const ids = (chat: ChannelState) => pageOf(chat).page.messages.map(({ id }) => Number(id.slice(1)));
const readBack = (chat: ChannelState, messages: ChannelMessage[], hasOlder = true) =>
  load(channelTransition(chat, { kind: 'older' }), reply(messages, undefined, { hasOlder }));
/** A page with sixty messages, which came in two parts. */
const long = () => pageOf(readBack(opened(numbered(31, 60), true), numbered(1, 30), false));

describe('channel messages', () => {
  it('opens a page only from the reply to the read it waits for', () => {
    const loading = channelTransition(closed, { kind: 'open', target });
    expect(loading).toEqual({ kind: 'loading', query: history });
    const query = wantedRead(loading)!;
    expect(load(loading)).toEqual({ kind: 'page', page: { ...page, ack: undefined }, query, read: { kind: 'none' }, next: { kind: 'none' } });
    expect(step(loading, request(query), ready, { ...reply(), requestId: 1 })).toBe(loading);

    // Closing, moving on and coming back each retire the read on its way.
    const reopened = channelTransition(closed, { kind: 'open', target });
    const other = channelTransition(loading, { kind: 'open', target: { ...target, channelId: 'd' } });
    for (const chat of [closed, reopened, other]) expect(run(chat, query)).toBe(chat);
    expect(channelTransition(loading, { kind: 'close' })).toEqual(closed);
    expect(channelTransition(closed, { kind: 'close' })).toBe(closed);
    expect(channelTransition(closed, { kind: 'turn', query: search })).toBe(closed);
    for (const kind of ['retry', 'older'] as const) expect(channelTransition(closed, { kind })).toBe(closed);
  });

  it('keeps the page on screen while it searches, and after that fails', () => {
    const chat = turn(search);
    expect(chat).toMatchObject({ kind: 'page', query: history, next: { kind: 'loading', query: search } });
    expect(wantedRead(chat)).toBe(search);
    expect(load(chat)).toMatchObject({ kind: 'page', query: search, next: { kind: 'none' } });
    for (const error of ['unavailable', 'rateLimited'] as const) {
      const failed = load(chat, failure(error));
      expect(failed).toMatchObject({ kind: 'page', query: history, next: { kind: 'failed', query: search, error } });
      expect(wantedRead(failed)).toBeUndefined();
      expect(wantedRead(channelTransition(failed, { kind: 'retry' }))).toBe(search);
    }
    expect(load(chat, failure('forbidden'))).toEqual({ kind: 'failed', query: search, error: 'forbidden' });
    expect(channelTransition(opened(), { kind: 'retry' })).toMatchObject({ next: { kind: 'none' } });
    const elsewhere = opened();
    expect(channelTransition(elsewhere, { kind: 'turn', query: { ...search, channelId: 'd' } })).toBe(elsewhere);
  });

  it('puts older messages above the ones on the page, and keeps the place', () => {
    const first = opened(numbered(31, 60), true);
    const loading = channelTransition(first, { kind: 'older' });
    expect(wantedRead(loading)).toEqual({ ...history, before: 'm31' });
    expect(channelTransition(loading, { kind: 'older' })).toBe(loading);
    const both = pageOf(load(loading, reply(numbered(1, 30))));
    expect(ids(both)).toEqual(ids(long()));
    expect(both).toMatchObject({ page: { hasOlder: false }, next: { kind: 'none' } });
    expect(both.query).toBe(first.query);
    // Nothing on screen changed, so nothing has to be drawn again.
    expect(both.page.messages[30]).toBe(first.page.messages[0]);
    // This is where the history begins.
    expect(channelTransition(both, { kind: 'older' })).toBe(both);
    expect(channelTransition(opened(), { kind: 'older' })).toMatchObject({ next: { kind: 'none' } });
    // A search has older results in the same way.
    const found = readBack(load(turn(search), reply(numbered(5, 9), undefined, { hasOlder: true })), numbered(1, 4));
    expect(ids(found)).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9]);
    expect(found).toMatchObject({ query: search });
  });

  it('offers older messages again after a busy server, and drops the page when they are denied', () => {
    const loading = channelTransition(opened(numbered(31, 60), true), { kind: 'older' });
    const query = wantedRead(loading)!;
    const failed = load(loading, failure('rateLimited'));
    expect(failed).toMatchObject({ kind: 'page', next: { kind: 'failed', query, error: 'rateLimited' } });
    // Scrolling does not ask again on its own.
    expect(channelTransition(failed, { kind: 'older' })).toBe(failed);
    expect(wantedRead(channelTransition(failed, { kind: 'retry' }))).toBe(query);
    expect(load(loading, failure('forbidden'))).toEqual({ kind: 'failed', query: history, error: 'forbidden' });
  });

  it('replaces only the part of the page that a reply covers', () => {
    const chat = long();
    const poll = (messages: ChannelMessage[], before?: string, more = {}) =>
      pageOf(run(chat, before ? { ...chat.query, before } : chat.query, reply(messages, undefined, more)));
    // Nothing changed, also when the older part has more above it.
    expect(poll(numbered(31, 60), undefined, { hasOlder: true }).page).toBe(chat.page);
    expect(poll(numbered(11, 40), 'm41', { hasOlder: true }).page).toBe(chat.page);
    // Two arrived, one was deleted, and one was edited.
    const end = [...numbered(33, 44), { ...numbered(45, 45)[0]!, body: 'Edited', revision: 1 }, ...numbered(47, 62)];
    const moved = poll(end, undefined, { hasOlder: true });
    expect(ids(moved)).toEqual([...numbered(1, 45), ...numbered(47, 62)].map(({ sentAt }) => sentAt));
    expect(moved.page).toMatchObject({ hasOlder: false });
    expect(moved.page.messages[44]).toMatchObject({ body: 'Edited' });
    expect(moved.page.messages[43]).toBe(chat.page.messages[43]);
    // The same further up. What comes after the part stays.
    expect(ids(poll([...numbered(11, 19), ...numbered(21, 39)], 'm41', { hasOlder: true })))
      .toEqual([...numbered(1, 19), ...numbered(21, 39), ...numbered(41, 60)].map(({ sentAt }) => sentAt));
    // It reaches further back than the page, or the history now begins there.
    expect(poll([...numbered(-3, 0), ...numbered(1, 9)], 'm10', { hasOlder: true })).toMatchObject({ page: { hasOlder: true } });
    expect(ids(poll([], 'm10'))).toEqual(numbered(10, 60).map(({ sentAt }) => sentAt));
    // It ends at a message that left the page in the meantime.
    expect(poll(numbered(1, 3), 'gone').page).toBe(chat.page);
  });

  it('starts the page again when the end went on too far to meet it', () => {
    const chat = channelTransition(opened(numbered(1, 30), true), { kind: 'older' });
    const next = pageOf(run(chat, pageOf(chat).query, reply(numbered(70, 99), undefined, { hasOlder: true })));
    expect(ids(next)).toEqual(numbered(70, 99).map(({ sentAt }) => sentAt));
    // Nobody waits anymore for what was above the first page.
    expect(next).toMatchObject({ page: { hasOlder: true }, next: { kind: 'none' } });
    expect(run(next, wantedRead(chat)!, reply(numbered(-9, 0)))).toMatchObject({ page: next.page });
  });

  it('offers a retry when there is nothing to show yet', () => {
    const loading = channelTransition(closed, { kind: 'open', target });
    const failed = load(loading, failure('unavailable'));
    expect(failed).toEqual({ kind: 'failed', query: history, error: 'unavailable' });
    expect(wantedRead(failed)).toBeUndefined();
    for (const event of [{ kind: 'retry' }, { kind: 'open', target }] as const) {
      expect(channelTransition(failed, event)).toEqual(loading);
    }
    expect(channelTransition(failed, { kind: 'turn', query: search })).toEqual({ kind: 'loading', query: search });
  });

  it('keeps the page through a busy poll and drops it on any other refusal', () => {
    const open = opened();
    for (const error of ['unavailable', 'rateLimited'] as const) expect(run(open, open.query, failure(error))).toBe(open);
    for (const error of ['forbidden', 'notFound', 'invalid'] as const) {
      expect(run(open, open.query, failure(error))).toEqual({ kind: 'failed', query: open.query, error });
    }
    expect(run(open, open.query, reply([{ id: 'm' }]))).toMatchObject({ query: open.query, page: { messages: [{ id: 'm' }] } });
    // A poll of the page does not end the search that is on its way.
    const searching = pageOf(turn(search));
    expect(run(searching, searching.query, reply([{ id: 'm' }]))).toMatchObject({ next: { kind: 'loading', query: search } });
    expect(run(searching, searching.query, failure('unavailable'))).toBe(searching);
  });

  it('reads on from another message when the one it starts from was deleted', () => {
    for (const start of [opened(numbered(31, 60), true), load(turn(search), reply(numbered(31, 60), undefined, { hasOlder: true }))]) {
      const { query } = pageOf(start);
      const gone = load(channelTransition(start, { kind: 'older' }), failure('notFound'));
      expect(ids(gone)).toEqual(numbered(32, 60).map(({ sentAt }) => sentAt));
      expect(wantedRead(gone)).toBe(query);
      // The end shows what is really there, and older messages are next again.
      const whole = load(gone, reply(numbered(32, 60), undefined, { hasOlder: true }));
      expect(wantedRead(channelTransition(whole, { kind: 'older' }))).toEqual({ ...query, before: 'm32' });
    }
  });

  it('finds an end when all older messages were deleted', () => {
    const reads: (string | undefined)[] = [];
    let chat = channelTransition({ ...long(), page: { ...long().page, hasOlder: true } }, { kind: 'older' });
    for (let query = wantedRead(chat); query && reads.length < 10; query = wantedRead(chat)) {
      reads.push(query.before);
      chat = load(chat, query.before ? failure('notFound') : reply(numbered(58, 60)));
    }
    expect(reads).toEqual(['m1', 'm31', undefined]);
    expect(ids(chat)).toEqual([58, 59, 60]);
    // A poll that finds a deleted message only reads its part again.
    const polled = run(long(), { ...history, before: 'm20' }, failure('notFound'));
    expect(ids(polled)).not.toContain(20);
    expect(wantedRead(polled)).toEqual({ ...history, before: 'm50' });
  });

  it('keeps the page when the server refuses a search term', () => {
    expect(load(turn(search), failure('invalid')))
      .toMatchObject({ kind: 'page', query: history, next: { kind: 'failed', query: search, error: 'invalid' } });
  });

  it('closes at once on a new block, lost access or a changed DM, even during a read or write', () => {
    const open = opened();
    const loading = channelTransition(closed, { kind: 'open', target });
    for (const groups of [[blocked], [], [{ ...group, channels: [] }], [{ ...group, direct: { state: 'archived' as const, peer: 'p' } }]]) {
      expect(accessChanged([group], groups, target)).toBe(true);
      expect(step(open, ready, push(ready, groups))).toEqual(closed);
      for (const [chat, command, answer] of [[loading, wantedRead(loading)!, reply()], [open, open.query, reply()],
        [open, post, reply([], post.nonce)]] as const) {
        const pending = request(command);
        const changed = push(pending, groups);
        expect(step(chat, pending, changed)).toEqual(closed);
        // Opening it again starts a read of its own. Restored access cannot
        // revive the old one.
        const again = channelTransition(closed, { kind: 'open', target });
        const restored = push(changed, [group]);
        if (!groups[0]?.direct) expect(step(again, changed, restored)).toBe(again);
        expect(step(again, restored, ready, answer)).toBe(again);
      }
    }
    expect(step(open, ready, push(ready, [{ ...group, name: 'Renamed' }]))).toBe(open);
    expect(accessChanged([group], [{ ...group, name: 'Renamed' }], target)).toBe(false);
  });

  it('closes as soon as the user blocks someone or ends this DM', () => {
    const direct = (state: 'active' | 'archived'): GroupsState =>
      ({ ...ready, groups: [{ ...group, direct: { state, peer: 'p' } }] });
    const open = opened();
    expect(step(open, ready, request({ type: 'block', code: 'x' }))).toEqual(closed);
    expect(step(open, direct('active'), request({ type: 'endDirect', id: 'g' }, direct('active')))).toEqual(closed);
    expect(step(open, direct('archived'), request({ type: 'eraseArchive', id: 'g' }, direct('archived')))).toEqual(closed);
    expect(step(open, ready, request({ type: 'rename', groupId: 'g', name: 'x' }))).toBe(open);
  });

  it('keeps the page through a lost connection and reads it again afterwards', () => {
    const open = opened();
    const offline = step(open, ready, lost);
    expect(offline).toEqual({ ...open, next: { kind: 'loading', query: open.query } });
    for (const state of [{ kind: 'connecting' }, { kind: 'authenticating' }, { kind: 'loading', requestId: 1 }] as const) {
      expect(step(offline, lost, state)).toBe(offline);
    }
    // The first roster of the new socket is compared with the last one seen.
    const loading: GroupsState = { kind: 'loading', requestId: 1 };
    expect(channelAfter(offline, { prior: loading, next: ready, before: [group] })).toBe(offline);
    expect(channelAfter(offline, { prior: loading, next: { ...ready, groups: [blocked] }, before: [group] })).toEqual(closed);
    expect(load(offline)).toMatchObject({ kind: 'page', query: open.query, next: { kind: 'none' } });

    // A search on its way is still what the user asked for. Older messages can
    // wait until the page is up to date.
    expect(step(turn(search), ready, lost)).toMatchObject({ next: { kind: 'loading', query: search } });
    const back = channelTransition(long(), { kind: 'older' });
    expect(wantedRead(step(back, ready, lost))).toEqual(history);
    const empty = channelTransition(closed, { kind: 'open', target });
    expect(step(empty, request(wantedRead(empty)!), lost)).toBe(empty);
    expect(step(load(empty, failure('unavailable')), ready, lost)).toEqual(empty);
  });

  it('drops everything when the server denies access or the account moves', () => {
    for (const next of [{ kind: 'failed', error: 'accessChanged' }, { kind: 'failed', error: 'forbidden' },
      { kind: 'recovered', publicKey: 'k' }] as const) {
      for (const chat of [opened(), channelTransition(closed, { kind: 'open', target })]) expect(step(chat, ready, next)).toEqual(closed);
    }
  });

  it('shows the end of the history after a write, and stays in place', () => {
    const chat = long();
    const mine = { id: 'm61', author: 'me', body: 'hi', sentAt: 61, revision: 0 };
    for (const command of [
      post,
      { ...target, type: 'markRead', through: 'm60' },
      { ...target, type: 'editMessage', messageId: 'm60', revision: 0, body: 'Text' },
      { ...target, type: 'deleteMessage', messageId: 'other', revision: 0 },
      { ...target, type: 'setReaction', messageId: 'm60', revision: 0, reaction: 'like', active: true },
      { ...target, type: 'react', messageId: 'm60', emoji: '🎉', active: true },
    ] as const) {
      const after = pageOf(run(chat, command, reply([...numbered(32, 60), mine], command.type === 'postMessage' ? post.nonce : undefined, { hasOlder: true })));
      expect(ids(after)).toEqual(numbered(1, 61).map(({ sentAt }) => sentAt));
      expect(after.query).toBe(chat.query);
    }
    // A read that the user asked for meanwhile still follows.
    expect(run(turn(search), post, reply([mine], post.nonce))).toMatchObject({ next: { kind: 'loading', query: search } });
  });

  it('leaves a search for the latest messages after a post, and stays in it after other writes', () => {
    const searching = pageOf(load(turn(search), reply(numbered(1, 3))));
    expect(run(searching, post, reply(numbered(60, 61), post.nonce))).toMatchObject({ query: history, page: { messages: numbered(60, 61) } });
    for (const command of [{ ...target, type: 'markRead', through: 'm60' },
      { ...target, type: 'setReaction', messageId: 'm2', revision: 0, reaction: 'like', active: true },
      { ...target, type: 'react', messageId: 'm2', emoji: '🎉', active: true }] as const) {
      expect(pageOf(run(searching, command, reply(numbered(60, 61)))).page).toBe(searching.page);
    }
  });

  it('changes and removes a message wherever it stands on the page', () => {
    for (const chat of [long(), pageOf(load(turn(search), reply(numbered(1, 3))))]) {
      const latest = reply(numbered(31, 60), undefined, { hasOlder: true });
      const edited = pageOf(run(chat, { ...target, type: 'editMessage', messageId: 'm2', revision: 0, body: 'New words' }, latest));
      expect(edited.page.messages[1]).toMatchObject({ id: 'm2', body: 'New words', revision: 1 });
      expect(edited.page.messages[2]).toBe(chat.page.messages[2]);
      const less = run(edited, { ...target, type: 'deleteMessage', messageId: 'm2', revision: 1 }, latest);
      expect(ids(less).slice(0, 2)).toEqual([1, 3]);
    }
  });

  it('forgets that messages further up were unread once everything was read', () => {
    const chat = pageOf(readBack(opened(numbered(31, 60, { unread: true }), true), numbered(1, 30, { unread: true })));
    const end = (unread: boolean) => reply(numbered(31, 60, { unread }), undefined, { hasOlder: true });
    const unread = (state: ChannelState) => pageOf(state).page.messages.filter(message => message.unread).length;
    expect(unread(chat)).toBe(60);
    expect(unread(run(chat, chat.query, end(true)))).toBe(60);
    expect(unread(run(chat, { ...target, type: 'markRead', through: 'm60' }, end(false)))).toBe(0);
  });

  it('ignores a write for a conversation that is not open', () => {
    const roster: GroupsState = { ...ready, groups: [{ ...group, channels: [...group.channels, { id: 'd', kind: 'text', name: 'plans' }] }] };
    const open = opened();
    const elsewhere = { ...post, channelId: 'd' };
    const answer = { requestId: 2, result: { type: 'ok', reply: { ...page, channelId: 'd', messages: [], ack: post.nonce } } } as GroupResponse;
    expect(run(open, elsewhere, answer, roster)).toBe(open);
    expect(run(open, elsewhere, failure('forbidden'), roster)).toBe(open);
    const loading = channelTransition(closed, { kind: 'open', target });
    expect(run(loading, post, reply([], post.nonce))).toBe(loading);
  });

  it.each([
    { ...post, replyTo: { id: 'm', revision: 0 } },
    { ...target, type: 'setReaction', messageId: 'm', revision: 0, reaction: 'like', active: true },
    { ...target, type: 'react', messageId: 'm', emoji: '🎉', active: true },
    { ...target, type: 'markRead', through: 'm' },
    { ...target, type: 'editMessage', messageId: 'm', revision: 0, body: 'edit' },
    { ...target, type: 'deleteMessage', messageId: 'm', revision: 0 },
  ] as const)('keeps the page when a $type targets a changed or deleted message', command => {
    const open = opened();
    for (const error of ['notFound', 'conflict', 'unavailable'] as const) expect(run(open, command, failure(error))).toBe(open);
    expect(run(open, command, failure('forbidden'))).toEqual(closed);
  });

  it('shows a kept page at once on return and reads it again', () => {
    const open = opened();
    const kept = keptPage(open, false);
    expect(kept).toEqual({ page: open.page, query: open.query });
    expect(channelTransition(closed, { kind: 'open', target, kept }))
      .toEqual({ ...open, next: { kind: 'loading', query: open.query } });
    expect(keptPage(load(turn(search)), false)).toBeUndefined();
    expect(keptPage(closed, false)).toBeUndefined();
    // Coming back to the page that is still open catches up in place.
    expect(channelTransition(open, { kind: 'open', target })).toEqual({ ...open, next: { kind: 'loading', query: open.query } });
    const searching = turn(search);
    expect(channelTransition(searching, { kind: 'open', target })).toBe(searching);
  });

  it('goes back from a search to the page as it was, and reads it again', () => {
    const chat = long();
    const found = load(channelTransition(chat, { kind: 'turn', query: search }), reply(numbered(1, 3)));
    const back = pageOf(channelTransition(found, { kind: 'turn', query: { ...history }, kept: keptPage(chat, false) }));
    expect(back).toMatchObject({ page: chat.page, next: { kind: 'loading', query: chat.query } });
    expect(back.query).toBe(chat.query);
    // Without one the results stay until the messages are here.
    expect(channelTransition(found, { kind: 'turn', query: { ...history } })).toMatchObject({ query: search, next: { kind: 'loading' } });
  });

  it('keeps a long page whole only for someone who is further up in it', () => {
    const chat = pageOf(readBack({ ...long(), page: { ...long().page, hasOlder: true } }, numbered(-9, 0), false));
    expect(keptPage(chat, false)!.page).toBe(chat.page);
    const kept = keptPage(chat, true)!;
    expect(kept.page).toMatchObject({ hasOlder: true, messages: numbered(1, 60) });
    expect(kept.query).toBe(chat.query);
    const short = opened(numbered(1, 30));
    expect(keptPage(short, true)!.page).toBe(short.page);
  });

  it('forgets kept pages on everything that closes an open one', () => {
    const kept = new Map([['g/c', keptPage(opened(), true)!]]);
    const after = (prior: GroupsState, next: GroupsState) => keptAfter(kept, { prior, next, before: groupsOf(prior) }).size;
    expect(keptAfter(kept, { prior: ready, next: push(ready, [{ ...group, name: 'x' }]), before: [group] })).toBe(kept);
    expect(after(ready, lost)).toBe(1);
    expect(after(ready, push(ready, [blocked]))).toBe(0);
    expect(after(ready, push(ready, []))).toBe(0);
    expect(after(ready, request({ type: 'block', code: 'x' }))).toBe(0);
    expect(after(ready, { kind: 'failed', error: 'accessChanged' })).toBe(0);
  });

  it('refreshes stale unread markers after a linked read, even with older history', () => {
    const messages = ['a', 'b'].map(id => ({ id, author: 'friend', body: id, sentAt: 1, unread: true }));
    const chat = load(channelTransition(closed, { kind: 'open', target }), reply(messages, undefined, { hasOlder: true }));
    if (chat.kind !== 'page') throw Error('Expected a page');
    const roster = (unread: number): GroupsState => ({ ...ready,
      groups: [{ ...group, channels: [{ ...group.channels[0]!, unread }] }] });
    expect(unreadRefresh(chat, roster(2), roster(1))).toBe(chat.query);
    expect(unreadRefresh(chat, roster(2), ready)).toBe(chat.query);
    expect(unreadRefresh(chat, roster(3), roster(2))).toBeUndefined();
    expect(unreadRefresh(chat, request(chat.query), ready)).toBeUndefined();
    expect(unreadRefresh({ ...chat, query: search }, roster(2), ready)).toBeUndefined();
  });

  it('refreshes only idle latest history on rising or unaccounted unread messages', () => {
    const chat = opened();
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
    expect(unreadRefresh({ ...chat, query: search }, ready, pushed)).toBeUndefined();
    // A read that is already wanted goes first.
    expect(unreadRefresh(turn(search), ready, pushed)).toBeUndefined();
  });

  it('catches unread changes on a solicited list without chaining more history reads', () => {
    const chat = opened();
    const listing = transition(ready, { kind: 'request', requestId: 7, command: { type: 'list' } });
    const groups = [{ ...group, channels: [{ ...group.channels[0]!, unread: 1 }] }];
    const next = transition(listing, { kind: 'response', response: {
      requestId: 7, result: { type: 'ok', reply: { type: 'snapshot', groups } },
    } });
    expect(unreadRefresh(chat, listing, next)).toBe(chat.query);
    expect(unreadRefresh(chat, listing, ready)).toBeUndefined();
    expect(unreadRefresh(chat, request(chat.query), next)).toBeUndefined();
    expect(unreadRefresh(chat, listing, { ...ready, groups: [] })).toBeUndefined();
    expect(unreadRefresh({ ...chat, query: search }, listing, next)).toBeUndefined();
  });

  it('rechecks a push held behind another command without chasing older unread history', () => {
    const chat = opened();
    const pending = transition(ready, { kind: 'request', requestId: 8, command: { type: 'listBlocks' } });
    const pushed = push(pending, [{ ...group, channels: [{ ...group.channels[0]!, unread: 2 }] }]);
    const next = transition(pushed, { kind: 'response', response: {
      requestId: 8, result: { type: 'ok', reply: { type: 'blocks', codes: [] } },
    } });
    const message = { id: 'm', body: 'one', author: 'other', sentAt: 1, unread: true };
    const visible = { ...chat, page: { ...chat.page, messages: [message] } };
    expect(unreadRefresh(visible, pending, pushed)).toBeUndefined();
    expect(unreadRefresh(visible, pushed, next)).toBe(chat.query);
    expect(unreadRefresh({ ...visible, page: { ...visible.page, hasOlder: true } }, pushed, next)).toBeUndefined();
  });

  it('searches pasted text without the control characters the server refuses', () => {
    expect(searchTerm(' foo\tbar\u0000 ')).toBe('foo bar');
    expect(searchTerm('\t \n')).toBe('');
  });

  it('retains search on refresh and never marks a filtered page read', () => {
    const unread = { id: 'm', body: 'game', author: 'other', sentAt: 1, unread: true };
    const result = load(turn(search), reply([unread]));
    expect(result).toMatchObject({ kind: 'page', query: search, read: { kind: 'none' } });
    expect(run(result, search)).toMatchObject({ query: search });
  });

  it('opens an archive only when the user asks', () => {
    const active = [{ ...group, direct: { state: 'active' as const, peer: 'friend' } }];
    const archived = [{ ...group, direct: { state: 'archived' as const, peer: 'friend' } }];
    const roster: GroupsState = { ...ready, groups: archived };
    expect(opensItself([group], target)).toBe(true);
    expect(opensItself(active, target)).toBe(true);
    expect(opensItself(archived, target)).toBe(false);
    expect(opensItself([{ ...group, direct: { state: 'incoming', peer: 'friend' } }], target)).toBe(false);
    expect(opensItself([], target)).toBe(false);
    const open = opened();
    expect(step(open, { ...ready, groups: active }, roster)).toEqual(closed);
    const asked = channelTransition(closed, { kind: 'open', target });
    expect(load(asked, reply(), roster)).toMatchObject({ kind: 'page', read: { kind: 'none' } });
    // It stays read only.
    expect(request(post, roster)).toBe(roster);
    expect(request({ ...target, type: 'markRead', through: 'm' }, roster)).toBe(roster);
  });

  it('advances through the latest rendered tail once and rearms for new arrivals', () => {
    const incoming = { id: 'm', author: 'peer', body: 'new', sentAt: 1, unread: true };
    const unseen = reply([incoming, { ...incoming, id: 'tail', unread: false }]);
    expect(load(turn(search), unseen)).toMatchObject({ read: { kind: 'none' } });
    const badge: GroupsState = { ...ready, groups: [{ ...group, channels: group.channels.map(channel => ({ ...channel, unread: 4 })) }] };
    const loading = channelTransition(closed, { kind: 'open', target });
    expect(load(loading, reply([{ ...incoming, unread: false }], undefined, { hasOlder: true }), badge))
      .toMatchObject({ read: { kind: 'manual', command: { through: 'm' } } });
    const open = load(loading, unseen);
    if (open.kind !== 'page' || open.read.kind !== 'available') throw new Error('expected marker');
    const { command } = open.read;
    expect(command).toEqual({ type: 'markRead', groupId: 'g', channelId: 'c', through: 'tail' });
    const pending = request(command);
    const submitted = step(open, ready, pending);
    expect(submitted).toMatchObject({ read: { kind: 'submitted' } });
    expect(step(submitted, pending, ready, unseen)).toMatchObject({ read: { kind: 'submitted' } });
    expect(run(submitted, open.query, unseen)).toMatchObject({ read: { kind: 'submitted' } });
    expect(step(submitted, pending, ready, failure('rateLimited'))).toBe(submitted);
    expect(transition(pending, { kind: 'response', response: reply() })).toEqual(ready);
    expect(step(submitted, pending, ready, reply())).toMatchObject({ read: { kind: 'none' } });
    expect(step(submitted, pending, ready, reply([{ ...incoming, id: 'fresh' }])))
      .toMatchObject({ read: { kind: 'available', command: { through: 'fresh' } } });
  });

  it('limits bytes independently of visible character count and rejects controls', () => {
    expect(validMessage('a\nb\tc')).toBe(true);
    expect(validMessage(' \t')).toBe(false);
    expect(validMessage('a\u0000b')).toBe(false);
    expect(validMessage('é'.repeat(1536))).toBe(true);
    expect(validMessage('é'.repeat(1537))).toBe(false);
    expect([messageRoom(''), messageRoom('é'.repeat(1500)), messageRoom('é'.repeat(1536))]).toEqual([3072, 72, 0]);
    // Each of these takes four bytes, and one of them too many is one character.
    expect([messageRoom('\u{1f600}'.repeat(769)), messageRoom('a'.repeat(3084))]).toEqual([-1, -12]);
  });

  it('requires current text membership and matching acknowledgements', () => {
    expect(request({ ...history, channelId: 'other' })).toBe(ready);
    const pending = request(history);
    expect(transition(pending, { kind: 'response', response: reply() })).toEqual(ready);
    expect(transition(pending, { kind: 'response', response: reply([], 'bad') })).toMatchObject({ kind: 'failed' });
    expect(transition(request(post), { kind: 'response', response: reply() })).toMatchObject({ kind: 'failed' });
    const edit = request({ ...target, type: 'editMessage', messageId: 'm', body: 'edit', revision: 0 });
    expect(transition(edit, { kind: 'response', response: reply([], post.nonce) })).toMatchObject({ kind: 'failed' });
  });
});

describe('a reply', () => {
  const [original] = numbered(40, 40, { revision: 1 });
  const choice = { kind: 'replying', original: original! } as const;
  const gone = { kind: 'unavailable' };

  it('is pinned to the revision that someone chose', () => {
    const plain = { kind: 'plain' } as const;
    expect(resolveReply(plain, opened())).toBe(plain);
    expect(resolveReply(choice, opened(numbered(31, 60, { revision: 1 }), true))).toBe(choice);
    expect(resolveReply(choice, opened(numbered(31, 60, { revision: 2 }), true))).toEqual(gone);
    expect(replyTarget(choice)).toEqual({ id: 'm40', revision: 1 });
  });

  it('ends when its message is missing where it would be, and not when that part is not loaded', () => {
    const others = numbered(31, 60).filter(({ id }) => id !== 'm40');
    expect(resolveReply(choice, opened(others, true))).toEqual(gone);
    expect(resolveReply(choice, opened([], false))).toEqual(gone);
    // The history let go of it, a search shows other messages, or nothing is loaded yet.
    expect(resolveReply(choice, opened(numbered(41, 60), true))).toBe(choice);
    // This one was sent in the same second, so nobody can tell.
    expect(resolveReply(choice, opened([{ ...original!, id: 'twin' }, ...numbered(41, 60)], true))).toBe(choice);
    expect(resolveReply(choice, load(turn(search), reply(numbered(1, 3))))).toBe(choice);
    expect(resolveReply(choice, closed)).toBe(choice);
  });
});

describe('reactions', () => {
  const query = { ...search, query: 'test' };
  const message = { id: 'id', author: 'a', body: 'test', sentAt: 1, revision: 2, reactions: [], emojiReactions: [] };
  const rest = numbered(2, 28, { emojiReactions: [] });
  const open = pageOf(load(turn(query), reply([message, ...rest])));
  const pizza = { emoji: '🍕', active: true };

  it('asks for the part of the page around its message, and puts it there', () => {
    const command = reactionCommand(target, message, pizza, open)!;
    expect(command).toEqual({ type: 'react', ...target, messageId: 'id', emoji: '🍕', active: true, before: 'm17', query: 'test' });
    const after = { ...message, emojiReactions: [{ emoji: '🍕', by: ['me'] }] };
    const answer = reply([after, ...rest.slice(0, 15)]);
    expect(run(open, command, answer)).toMatchObject({ kind: 'page', query, page: { messages: [after, ...rest] }, read: { kind: 'none' } });
    // Near the end no other message is needed to find the part.
    expect(reactionCommand(target, rest.at(-16)!, pizza, open)).toMatchObject({ before: undefined, query: 'test' });
    expect(reactionCommand(target, rest.at(-17)!, pizza, open)).toMatchObject({ before: 'm28' });
    // Back in the history the reply to a search is about other messages.
    const latest = opened();
    expect(run(latest, command, answer)).toBe(latest);
    // It goes out as well when the message is no longer on screen.
    for (const shown of [undefined, latest]) expect(reactionCommand(target, message, pizza, shown)).toMatchObject({ before: undefined, query: undefined });
  });

  it('shows a reaction whose part ends at a message that was deleted meanwhile', () => {
    const [tenth] = numbered(10, 10, { emojiReactions: [] });
    const command = reactionCommand(target, tenth!, pizza, long())!;
    expect(command.before).toBe('m26');
    const less = pageOf(run(long(), { ...target, type: 'deleteMessage', messageId: 'm26', revision: 0 }, reply(numbered(31, 60), undefined, { hasOlder: true })));
    const after = { ...tenth!, emojiReactions: [{ emoji: '🍕', by: ['me'] }] };
    const answer = [...numbered(1, 9), after, ...numbered(11, 25)];
    const chat = pageOf(run(less, command, reply(answer)));
    expect(chat.page.messages).toEqual([...answer, ...numbered(27, 60)]);
    // One that has nothing in common with the page changes nothing there.
    expect(run(opened(numbered(31, 60), true), command, reply(answer))).toMatchObject({ page: { messages: numbered(31, 60) } });
  });

  it('knows which replies have a place on the page', () => {
    const whole = { ...page, messages: numbered(1, 25) };
    const react = (before?: string, terms?: string) => ({ ...target, ...pizza, type: 'react', messageId: 'm10', before, query: terms } as const);
    for (const command of [react(), react('m26'), react('gone'), post, { ...history, before: 'm26' }] as const) expect(hasPlace(long(), command, whole)).toBe(true);
    for (const command of [react('m26', 'test'), query, { ...post, channelId: 'd' }] as const) expect(hasPlace(long(), command, whole)).toBe(false);
    expect(hasPlace(long(), react('gone'), { ...page, messages: numbered(70, 90) })).toBe(false);
    expect(hasPlace(open, react(undefined, 'test'), whole)).toBe(true);
    expect(hasPlace(open, post, whole)).toBe(false);
  });

  it('keeps the places of the emoji when the first person takes one back', () => {
    const by = (...emoji: string[]) => emoji.map(one => ({ emoji: one, by: ['friend'] }));
    const now = (chat: ChannelState, ...emoji: string[]) =>
      pageOf(run(chat, history, reply([{ ...message, emojiReactions: by(...emoji) }])));
    const shown = (chat: Page) => chat.page.messages[0]!.emojiReactions!.map(({ emoji }) => emoji);
    const before = now(opened(), '👍', '❤️', '🎉');
    const other = now(before, '❤️', '🎉', '👍');
    expect(shown(other)).toEqual(['👍', '❤️', '🎉']);
    // Nothing on screen has to follow, because nothing changed there.
    expect(other.page).toBe(before.page);
    expect(shown(now(before, '🎉', '🍕', '👍', '🚀'))).toEqual(['👍', '🎉', '🍕', '🚀']);
  });

  it('sends an older server only the command and the five words that it knows', () => {
    const old = { ...message, emojiReactions: undefined };
    expect(Object.entries({ '👍': 'like', '❤️': 'love', '😂': 'laugh', '🎉': 'celebrate', '😮': 'surprised' }).map(([emoji, reaction]) =>
      expect(reactionCommand(target, old, { emoji, active: true }, open)).toEqual({ type: 'setReaction', ...target, messageId: 'id', revision: 2, reaction, active: true, before: 'm17', query: 'test' }))).toHaveLength(5);
    expect(reactionCommand(target, old, { emoji: '🍕', active: true }, open)).toBeUndefined();
  });

  it('sends nothing for a message that only shows them', () => {
    for (const quiet of [{ ...message, revision: undefined }, { ...message, reactions: undefined, emojiReactions: undefined }]) {
      expect(reactionCommand(target, quiet, { emoji: '👍', active: true }, open)).toBeUndefined();
    }
  });
});
