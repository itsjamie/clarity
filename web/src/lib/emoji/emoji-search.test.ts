import examples from '@/generated/emoji-search.json';

import { emojiCalled, searchEmoji } from './emoji-search';

it.each(examples)('finds the same as the server for “$query”', ({ query, first }) => {
  const found = searchEmoji(query).map(({ text }) => text);
  // The file has twelve of them at most.
  expect(found.slice(0, 12)).toEqual(first);
});

it.each([
  ['joy', '😂'], ['heart', '❤️'], ['red_heart', '❤️'], ['smile', '😄'], ['ok', '🆗'], ['OK', '🆗'], ['+1', '👍'], ['100', '💯'], ['upside-down_face', '🙃'],
])('finds what someone means with “:%s:”', (word, emoji) => {
  expect(emojiCalled(word)[0]?.text).toBe(emoji);
});

it('finds nothing for a word that only begins like one', () => {
  for (const word of ['jo', '1', '', '_', 'thumbs']) expect(emojiCalled(word)).toEqual([]);
});
