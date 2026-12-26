import type { ChannelMessage } from '@/generated/protocol';
import { beginsHigher, newFurtherUp, newLineTransition, noLine, type NewLine } from './new-line-machine';

/** Messages by their number. The ones from `unread` on were not read yet. */
const page = (count: number, unread = Infinity) => Array.from({ length: count }, (_, index): ChannelMessage =>
  ({ id: 'm' + index, author: 'friend', body: 'Text', sentAt: index, unread: index >= unread }));
const see = (line: NewLine, messages: ChannelMessage[], watched = false) => newLineTransition(line, { kind: 'page', messages, watched });
const unread = see(noLine, page(5, 3));
const read = newLineTransition(unread, { kind: 'reached', through: 'm4' });

it('stands above the first unread message', () => {
  expect(unread).toEqual({ kind: 'unread', id: 'm3', sight: 'unknown' });
  expect(see(unread, page(8, 3))).toBe(unread);
  expect(see(noLine, page(5))).toBe(noLine);
});

it('follows what other devices read, and what was unread further up', () => {
  expect(see(unread, page(5, 4))).toMatchObject({ kind: 'unread', id: 'm4' });
  expect(see(unread, page(5, 1))).toMatchObject({ kind: 'unread', id: 'm1' });
  expect(see(unread, page(5))).toBe(noLine);
});

it('stays where it was after reading to the end', () => {
  expect(read).toEqual({ kind: 'read', id: 'm3', sight: 'unknown', through: 'm4' });
  // The server has not heard of it yet, and then it has.
  expect(see(read, page(5, 3))).toBe(read);
  expect(see(read, page(5))).toBe(read);
  // More of them arrive while someone watches.
  expect(see(read, page(6, 5), true)).toBe(read);
  expect(newLineTransition(read, { kind: 'reached', through: 'm5' })).toMatchObject({ kind: 'read', id: 'm3', through: 'm5' });
});

it('moves down to what arrived while nobody watched', () => {
  expect(see(read, page(7, 5))).toMatchObject({ kind: 'unread', id: 'm5' });
  expect(see(noLine, page(7, 5))).toMatchObject({ kind: 'unread', id: 'm5' });
});

it('never comes up for messages that someone sees arriving', () => {
  expect(see(noLine, page(6, 5), true)).toBe(noLine);
  expect(newLineTransition(noLine, { kind: 'reached', through: 'm5' })).toBe(noLine);
});

it('goes when someone writes or marks everything as read', () => {
  for (const line of [unread, read]) expect(newLineTransition(line, { kind: 'clear' })).toBe(noLine);
});

it('knows whether it was on screen, until it moves', () => {
  const sight = (line: NewLine, sight: 'above' | 'seen', id = 'm3') => newLineTransition(line, { kind: 'sight', id, sight });
  const above = sight(unread, 'above');
  expect(above).toMatchObject({ kind: 'unread', sight: 'above' });
  const seen = sight(above, 'seen');
  expect(sight(seen, 'above')).toBe(seen);
  expect(newLineTransition(above, { kind: 'reached', through: 'm4' })).toMatchObject({ kind: 'read', sight: 'above' });
  expect(see(seen, page(5, 4))).toMatchObject({ id: 'm4', sight: 'unknown' });
  // The news is about a line that stood somewhere else.
  expect(sight(unread, 'above', 'm1')).toBe(unread);
  expect(sight(noLine, 'above')).toBe(noLine);
});

it('has to be looked for while everything on the page is unread, but not forever', () => {
  const line = see(noLine, page(30, 0));
  const older = (messages: ChannelMessage[], hasOlder = true) => beginsHigher(line, { messages, hasOlder }, 'you');
  expect(older(page(30, 0))).toBe(true);
  // Your own messages are never unread.
  expect(older([{ id: 'mine', author: 'you', body: 'Text', sentAt: 0 }, ...page(29, 0)])).toBe(true);
  expect(older(page(30, 1))).toBe(false);
  expect(older(page(30, 0), false)).toBe(false);
  expect(older(page(300, 0))).toBe(false);
  expect(beginsHigher(read, { messages: page(30, 0), hasOlder: true }, 'you')).toBe(false);
});

it('counts the new messages of others for someone who has to go up to them', () => {
  const above = newLineTransition(unread, { kind: 'sight', id: 'm3', sight: 'above' });
  expect(newFurtherUp(above, page(9, 3), 'you')).toBe(6);
  expect(newFurtherUp(above, page(9, 3), 'friend')).toBe(0);
  // The ones after `through` arrived while someone watched.
  expect(newFurtherUp(newLineTransition(above, { kind: 'reached', through: 'm4' }), page(9), 'you')).toBe(2);
  expect(newFurtherUp(above, page(2), 'you')).toBe(0);
  for (const line of [noLine, unread, newLineTransition(above, { kind: 'sight', id: 'm3', sight: 'seen' })]) expect(newFurtherUp(line, page(9, 3), 'you')).toBe(0);
});
