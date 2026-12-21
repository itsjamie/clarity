import { channelAfter, validMessage, type ChannelState } from './channel-machine';
import { transition, type GroupsState } from './groups-machine';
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
  it('limits bytes independently of visible character count and rejects controls', () => {
    expect(validMessage('a\nb\tc')).toBe(true);
    expect(validMessage(' \t')).toBe(false);
    expect(validMessage('a\u0000b')).toBe(false);
    expect(validMessage('é'.repeat(750))).toBe(true);
    expect(validMessage('é'.repeat(751))).toBe(false);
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
    expect(channelAfter(sent, request(history), ready, unavailable)).toEqual(closed);
  });
});
