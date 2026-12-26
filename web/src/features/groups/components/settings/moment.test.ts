import { moment, sentence } from './moment';

const now = new Date(2026, 11, 30, 22);
const at = (year: number, month: number, day: number) => moment(new Date(year, month, day, 9, 5).getTime() / 1000, now);
const time = new Date(2026, 11, 30, 9, 5).toLocaleTimeString(undefined, { timeStyle: 'short' });

it('says when the way people say it', () => {
  expect(at(2026, 11, 30)).toBe('today at ' + time);
  expect(at(2026, 11, 31)).toBe('tomorrow at ' + time);
  // Over the end of the year as well.
  expect(at(2027, 0, 5)).toBe(new Date(2027, 0, 5).toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' }) + ' at ' + time);
});

it('ends a sentence with one period, also after a time that brings its own', () => {
  expect(sentence('Works until today at 14:05')).toBe('Works until today at 14:05.');
  expect(sentence('Works until today at 2:05 p.m.')).toBe('Works until today at 2:05 p.m.');
});
