import type { ChannelMessage } from '@/generated/protocol';
import { excerptOf, jumpTransition, resting, type Goal, type Jump } from './jump-machine';

const message = (id: string, body: string, author = 'mara'): ChannelMessage => ({ id, author, body, sentAt: 1 });
const loaded = (jump: Jump, messages: ChannelMessage[], more: { hasOlder?: boolean; failed?: boolean } = {}) =>
  jumpTransition(jump, { kind: 'loaded', loaded: { messages, hasOlder: false, failed: false, ...more } });
const seek = (goal: Goal) => jumpTransition(resting, { kind: 'seek', goal });
const original: Goal = { kind: 'original', reply: 'r', author: 'mara', excerpt: 'See you at nine' };
const reply = message('r', 'Fine', 'dan');

it('finds the closest message before the reply that reads like its quote', () => {
  const page = [message('a', 'See you at nine'), message('b', 'See  you\nat nine '), message('c', 'See you at nine', 'dan'), reply, message('d', 'See you at nine')];
  expect(loaded(seek(original), page)).toEqual({ kind: 'found', id: 'b' });
  expect(loaded(seek({ kind: 'message', id: 'd' }), page)).toEqual({ kind: 'found', id: 'd' });
});

it('reads back until the message is there, or nothing is left to read', () => {
  const seeking = seek(original);
  expect(loaded(seeking, [reply], { hasOlder: true })).toBe(seeking);
  // From a search result, the reply itself may be further up as well.
  expect(loaded(seeking, [message('a', 'See you at nine')], { hasOlder: true })).toBe(seeking);
  expect(loaded(seeking, [message('a', 'See you at nine'), reply], { hasOlder: true })).toEqual({ kind: 'found', id: 'a' });
  expect(loaded(seeking, [reply])).toEqual({ kind: 'missing' });
});

it('gives up after reading very far back, and when the history cannot be read', () => {
  const many = Array.from({ length: 1500 }, (_, index) => message('m' + index, 'Other words'));
  expect(loaded(seek(original), [...many, reply], { hasOlder: true })).toEqual({ kind: 'missing' });
  expect(loaded(seek(original), [reply], { hasOlder: true, failed: true })).toBe(resting);
});

it('rests when someone stops it, and starts over for another message', () => {
  for (const jump of [seek(original), loaded(seek(original), [message('a', 'See you at nine'), reply]), loaded(seek(original), [reply])]) {
    expect(jumpTransition(jump, { kind: 'rest' })).toBe(resting);
    expect(jumpTransition(jump, { kind: 'seek', goal: { kind: 'message', id: 'x' } })).toEqual({ kind: 'seeking', goal: { kind: 'message', id: 'x' } });
  }
  // Pages that arrive later change nothing.
  expect(loaded(resting, [reply])).toBe(resting);
});

it('says that a message was deleted, but never gives up looking for another one', () => {
  const lose = (jump: Jump) => jumpTransition(jump, { kind: 'deleted' });
  const seeking = seek(original), found: Jump = { kind: 'found', id: 'a' }, missing: Jump = { kind: 'missing' };
  for (const jump of [resting, found, missing, lose(resting)]) expect(lose(jump)).toEqual({ kind: 'deleted' });
  expect(lose(seeking)).toBe(seeking);
  expect(loaded(lose(resting), [reply])).toEqual({ kind: 'deleted' });
  expect(jumpTransition(lose(resting), { kind: 'rest' })).toBe(resting);
  expect(jumpTransition(lose(resting), { kind: 'seek', goal: original })).toEqual(seeking);
});

it('shortens a text like the server does', () => {
  expect(excerptOf('  one\n\n two\tthree ')).toBe('one two three');
  expect(excerptOf('x'.repeat(120))).toBe('x'.repeat(120));
  expect(excerptOf('x'.repeat(121))).toBe('x'.repeat(120) + '…');
  expect(excerptOf('😀'.repeat(121))).toBe('😀'.repeat(120) + '…');
});
