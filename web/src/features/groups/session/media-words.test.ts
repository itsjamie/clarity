import examples from '@/generated/media-words.json';
import type { MediaKind } from '@/generated/protocol';
import { mediaWords, playTime } from './media-words';

it('says the same words as the server', () => {
  expect(examples.length).toBeGreaterThan(20);
  for (const [kind, milliseconds, words] of examples) {
    expect(mediaWords(kind as MediaKind, milliseconds as number)).toBe(words);
  }
});

it('shows a second once it has passed', () => {
  expect([0, 0.99, 59.99, 60, 3599.9, 3600, 3725].map(playTime)).toEqual(['0:00', '0:00', '0:59', '1:00', '59:59', '1:00:00', '1:02:05']);
});
