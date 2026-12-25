import type { ChannelMessage } from '@/generated/protocol';
import type { Read, Shown } from './channel-machine';
import { Readings, type Sight } from './readings';

const target = { groupId: 'g', channelId: 'c' };
const query: Read = { type: 'history', ...target };
const numbered = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, index): ChannelMessage =>
  ({ id: 'm' + (from + index), author: 'friend', body: 'Text', sentAt: from + index }));
/** What the server answers, with the number that it has counted to. */
const reply = (messages: ChannelMessage[], activity?: number) => ({ type: 'messages', ...target, messages, hasOlder: false, activity }) as const;
const shown = (messages: ChannelMessage[]): Shown => ({ query, page: reply(messages) });
const whole = shown(numbered(1, 100));
/** A page of a hundred messages that were all read at once. */
const readAt = (now: number, activity?: number) => {
  const readings = new Readings();
  readings.read(reply(whole.page.messages, activity), undefined, now);
  return readings;
};
const sight = (first: number, last: number) => ({ first: 'm' + first, last: 'm' + last });
/** Reads what is due like the client, and says before which messages. */
const catchUp = (readings: Readings, sees: Sight, now: number, activity?: number) => {
  const reads: (string | undefined)[] = [];
  for (let due; (due = readings.due(whole, sees, now)); reads.push(due.before)) {
    if (reads.length === 9) throw Error('This never ends');
    const end = Number(due.before?.slice(1) ?? 101);
    readings.read(reply(numbered(Math.max(1, end - 30), end - 1), activity), due.before, now);
  }
  return reads;
};

it('reads what comes on screen, and only when it is old', () => {
  const readings = readAt(0);
  expect(catchUp(readings, sight(90, 100), 4_999)).toEqual([]);
  expect(readings.due(whole, sight(90, 100), 5_000)).toBe(query);
  // Further up it is only the part that ends there.
  expect(catchUp(readings, sight(20, 35), 5_000)).toEqual(['m36']);
  expect(catchUp(readings, sight(20, 35), 9_000)).toEqual([]);
  expect(catchUp(readings, sight(30, 45), 9_000)).toEqual(['m46']);
  expect(catchUp(readings, sight(90, 100), 9_000)).toEqual([undefined]);
});

it('reads a tall screen part by part, the oldest reading first', () => {
  expect(catchUp(readAt(0), sight(10, 80), 5_000)).toEqual(['m40', 'm70', 'm81']);
});

it('watches the end while nobody said what is on screen', () => {
  const readings = new Readings();
  expect(readings.due(whole, undefined, 0)).toBe(query);
  readings.read(reply(numbered(71, 100)), undefined, 0);
  expect(readings.due(whole, undefined, 4_000)).toBeUndefined();
  // Both messages just left the page.
  expect(readings.due(whole, sight(200, 201), 4_000)).toBeUndefined();
  // An empty conversation is watched too.
  const empty = shown([]);
  expect(readings.due(empty, undefined, 4_000)).toBeUndefined();
  expect(readings.due(empty, undefined, 5_000)).toBe(query);
});

it('reads again once for each new number in a roster, wherever the person reads', () => {
  const readings = readAt(0, 7);
  readings.count(7);
  expect(catchUp(readings, sight(90, 100), 0)).toEqual([]);
  // Several changes in one roster need one reading.
  readings.count(12);
  expect(catchUp(readings, sight(90, 100), 0, 12)).toEqual([undefined]);
  expect(catchUp(readings, sight(20, 35), 0, 12)).toEqual(['m36']);
  readings.count(12);
  expect(catchUp(readings, sight(90, 100), 0)).toEqual([]);
  // A new connection starts at any number, and the server can start over.
  readings.count(1);
  expect(catchUp(readings, sight(90, 100), 0, 1)).toEqual([undefined]);
});

it('takes a part for current that was read after the change', () => {
  const readings = readAt(0, 7);
  // A change of one's own, or of someone else on the way of a reading.
  readings.read(reply(numbered(71, 100), 8), undefined, 0);
  expect(catchUp(readings, sight(60, 100), 0)).toEqual([]);
  readings.count(8);
  expect(catchUp(readings, sight(90, 100), 0)).toEqual([]);
  expect(catchUp(readings, sight(60, 100), 0, 8)).toEqual(['m90']);
  // Someone else did something in the same moment.
  readings.read(reply(numbered(71, 100), 9), undefined, 0);
  readings.count(10);
  expect(catchUp(readings, sight(90, 100), 0, 10)).toEqual([undefined]);
});

it('reads a page once a minute for what the server does not count', () => {
  const readings = readAt(0, 7);
  readings.count(7);
  expect(readings.due(whole, sight(90, 100), 59_999)).toBeUndefined();
  expect(readings.due(whole, sight(90, 100), 60_000)).toBe(query);
});

it('reads an archive as rarely, although it has no number', () => {
  const readings = new Readings();
  readings.read(whole.page, undefined, 0, true);
  readings.count();
  expect(readings.due(whole, sight(90, 100), 59_999)).toBeUndefined();
  expect(readings.due(whole, sight(90, 100), 60_000)).toBe(query);
});

it('follows a server that starts to count, or stops', () => {
  const readings = readAt(0);
  readings.count();
  expect(catchUp(readings, sight(90, 100), 1_000)).toEqual([]);
  readings.count(4);
  expect(catchUp(readings, sight(90, 100), 1_000, 4)).toEqual([undefined]);
  expect(catchUp(readings, sight(90, 100), 9_000)).toEqual([]);
  readings.count();
  expect(catchUp(readings, sight(90, 100), 9_000)).toEqual([undefined]);
  expect(catchUp(readings, sight(90, 100), 14_000)).toEqual([undefined]);
});

it('keeps a pace of its own while someone changes things without a pause', () => {
  const readings = readAt(0, 0);
  const reads: number[] = [];
  for (let now = 1_000; now <= 30_000; now += 1_000) {
    readings.count(now);
    if (!readings.due(whole, sight(90, 100), now)) continue;
    readings.asked(now);
    readings.read(reply(numbered(71, 100), now), undefined, now);
    reads.push(now / 1_000);
  }
  expect(reads).toEqual([1, 2, 3, 6, 11, 16, 21, 26]);
  // After a rest the next change is read at once.
  readings.count(1);
  expect(readings.due(whole, sight(90, 100), 50_000)).toBe(query);
});

it('leaves a busy server alone for five seconds, whatever changes meanwhile', () => {
  const readings = readAt(0, 7);
  readings.count(8);
  readings.refused(1_000);
  readings.count(9);
  expect(readings.due(whole, sight(90, 100), 5_999)).toBeUndefined();
  expect(readings.due(whole, sight(20, 35), 5_999)).toBeUndefined();
  expect(catchUp(readings, sight(90, 100), 6_000, 9)).toEqual([undefined]);
});

it('reads everything on screen again when something else is there', () => {
  const readings = readAt(0, 7);
  readings.forget();
  readings.read(reply(numbered(71, 100), 7), undefined, 1);
  expect(catchUp(readings, sight(90, 100), 2)).toEqual([]);
  expect(catchUp(readings, sight(20, 35), 2, 7)).toEqual(['m36']);
});
