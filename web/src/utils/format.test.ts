import { timeInWords } from './format';

it.each([
  [0, '1 second'], [1_000, '1 second'], [1_001, '2 seconds'], [60_000, '60 seconds'], [119_000, '119 seconds'],
  [119_001, '2 minutes'], [300_000, '5 minutes'],
])('says %d ms in words', (milliseconds, words) => {
  expect(timeInWords(milliseconds)).toBe(words);
});
