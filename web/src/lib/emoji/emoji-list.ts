import { categories, type Emoji } from '@/generated/emoji';
import type { Reaction } from '@/generated/protocol';

let byText: Map<string, Emoji> | undefined;

/** The emoji with exactly this text. */
export function findEmoji(text: string): Emoji | undefined {
  byText ??= new Map(categories.flatMap(({ emoji }) => emoji).map((emoji) => [emoji.text, emoji]));
  return byText.get(text);
}

/** What people read and hear for an emoji. One that only a newer server knows stands for itself. */
export function emojiName(text: string): string {
  const name = findEmoji(text)?.name ?? text;
  return name.charAt(0).toUpperCase() + name.slice(1);
}

/** The five reactions of servers that do not take any emoji yet, in the order to offer them. */
export const fiveReactions: Readonly<Record<Reaction, string>> = {
  like: '\u{1f44d}', love: '\u2764\ufe0f', laugh: '\u{1f602}', celebrate: '\u{1f389}', surprised: '\u{1f62e}',
};
