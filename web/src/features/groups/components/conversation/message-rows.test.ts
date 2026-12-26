import type { ChannelMessage } from '@/generated/protocol';
import { dayLabel, messageRows } from './message-rows';

const noon = new Date(2026, 11, 21, 12).getTime() / 1000;
const message = (id: string, sentAt: number, more: Partial<ChannelMessage> = {}): ChannelMessage =>
  ({ id, author: 'clr-MARA-MARA', body: 'Hello', sentAt, ...more });
const grouped = (...messages: ChannelMessage[]) => messageRows(messages).map(row => row.grouped);

describe('rows of a history', () => {
  it('groups messages of one person within five minutes', () => {
    expect(grouped(message('a', noon), message('b', noon + 299), message('c', noon + 599))).toEqual([false, true, false]);
  });

  it('starts over for another person, a reply, and a clock that went back', () => {
    expect(grouped(message('a', noon), message('b', noon + 1, { author: 'clr-OTHE-RPER' }))).toEqual([false, false]);
    expect(grouped(message('a', noon), message('b', noon + 1, { reply: { kind: 'unavailable' } }))).toEqual([false, false]);
    expect(grouped(message('a', noon), message('b', noon - 1))).toEqual([false, false]);
  });

  it('starts over at midnight and below the line that says "New"', () => {
    const midnight = new Date(2026, 11, 22).getTime() / 1000;
    const rows = messageRows([message('a', midnight - 1), message('b', midnight), message('c', midnight + 1), message('d', midnight + 2)], 'c');
    expect(rows.map(row => row.newDay)).toEqual([true, true, false, false]);
    expect(rows.map(row => row.firstNew)).toEqual([false, false, true, false]);
    expect(rows.map(row => row.grouped)).toEqual([false, false, false, true]);
  });

  it('survives a time that no calendar has', () => {
    const [row] = messageRows([message('a', Number.MAX_SAFE_INTEGER)]);
    expect(row).toMatchObject({ newDay: false, grouped: false });
    expect(row!.sent).toBeUndefined();
    // The day goes on after it.
    expect(messageRows([message('a', noon), message('b', Number.MAX_SAFE_INTEGER), message('c', noon + 1)]).map(({ newDay }) => newDay))
      .toEqual([true, false, false]);
  });
});

describe('the name of a day', () => {
  const now = new Date(2027, 0, 1, 9);

  it('uses words for the last two days', () => {
    expect(dayLabel(new Date(2027, 0, 1, 0, 1), now)).toBe('Today');
    expect(dayLabel(new Date(2026, 11, 31, 23, 59), now)).toBe('Yesterday');
  });

  it('adds the year only when it is another one', () => {
    expect(dayLabel(new Date(2026, 11, 21), now)).toContain('2026');
    expect(dayLabel(new Date(2027, 5, 7), now)).not.toContain('2027');
  });
});
