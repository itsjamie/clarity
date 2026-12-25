import { loadAppSettings } from '@/lib/settings/app-settings';
import { emojiName, findEmoji, fiveReactions } from './emoji-list';
import { rememberEmoji } from './recent-emoji';

afterEach(() => localStorage.clear());

it('finds an emoji only by its exact text', () => {
  expect(findEmoji('😂')?.name).toBe('face with tears of joy');
  for (const text of ['', 'a', '😂😂', '👍🏽', '🇩🇪']) expect(findEmoji(text)).toBeUndefined();
  for (const text of Object.values(fiveReactions)) expect(findEmoji(text)).toBeDefined();
});

it('gives an emoji a name, also one that only the server knows', () => {
  expect(emojiName('❤️')).toBe('Red heart');
  expect(emojiName('🇩🇪')).toBe('🇩🇪');
});

it('remembers the last sixteen emoji on this device, the newest first and each once', () => {
  for (const text of ['👍', '🐻', '👍']) rememberEmoji(text);
  expect(loadAppSettings().recentEmoji).toEqual(['👍', '🐻']);
  const many = [...'😀😃😄😁😆😅🤣😂🙂🙃🫠😉😊😇🥰😍'];
  for (const text of many) rememberEmoji(text);
  expect(loadAppSettings().recentEmoji).toEqual(many.reverse());
});
