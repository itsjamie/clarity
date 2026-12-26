import { group, text } from '@/testing/groups-server';
import { newsTransition, noNews, withoutNews, type News } from './news-machine';

const at = { groupId: 'g', channelId: 't' };
const elsewhere = { groupId: 'g', channelId: 'n' };
const caughtUp: News = { kind: 'caughtUp', at };
const arriving: News = { kind: 'arriving', at, unread: 1, ticket: 4 };
const reads = (unread: number, where = at, ticket = 5) => ({ kind: 'changed', reading: { at: where, unread }, ticket }) as const;
const away = { kind: 'changed', ticket: 5 } as const;

it('begins only after everything else was read', () => {
  expect(newsTransition(noNews, reads(3))).toBe(noNews);
  expect(newsTransition(noNews, reads(0))).toEqual(caughtUp);
  expect(newsTransition(caughtUp, reads(0))).toBe(caughtUp);
  expect(newsTransition(caughtUp, reads(1))).toEqual({ kind: 'arriving', at, unread: 1, ticket: 5 });
});

it('starts over with another number, ends once all was read, and ignores what changes nothing', () => {
  expect(newsTransition(arriving, reads(1))).toBe(arriving);
  expect(newsTransition(arriving, reads(2))).toEqual({ kind: 'arriving', at, unread: 2, ticket: 5 });
  expect(newsTransition(arriving, reads(0))).toEqual(caughtUp);
});

it('ends when it was not read in time, but not because of an older wait', () => {
  expect(newsTransition(arriving, { kind: 'late', ticket: 3 })).toBe(arriving);
  expect(newsTransition(arriving, { kind: 'late', ticket: 4 })).toBe(noNews);
  expect(newsTransition(caughtUp, { kind: 'late', ticket: 4 })).toBe(caughtUp);
  expect(newsTransition(noNews, reads(1))).toBe(noNews);
});

it('ends when nobody reads there anymore', () => {
  expect(newsTransition(arriving, away)).toBe(noNews);
  expect(newsTransition(caughtUp, away)).toBe(noNews);
  expect(newsTransition(arriving, reads(1, elsewhere))).toBe(noNews);
  expect(newsTransition(caughtUp, reads(2, elsewhere))).toBe(noNews);
  expect(newsTransition(arriving, reads(0, elsewhere))).toEqual({ kind: 'caughtUp', at: elsewhere });
});

it('keeps only the conversation that is being read unmarked', () => {
  const groups = [group({ channels: [text('t', 'general', { unread: 1, mentions: 1 }), text('n', 'news', { unread: 2 })] }), group({ id: 'h' })];
  expect(withoutNews(groups, caughtUp)).toBe(groups);
  const shown = withoutNews(groups, arriving);
  expect(shown[0]!.channels).toEqual([text('t', 'general', { unread: 0, mentions: 0 }), text('n', 'news', { unread: 2 })]);
  expect(shown[1]).toBe(groups[1]);
});
