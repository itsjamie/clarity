import { categories, type Category, type Emoji } from '@/generated/emoji';

import { emojiCalled, searchEmoji } from './emoji-search';

const SIDE = 32;

const drawn = new Map<number, boolean>();
let offered: Category[] | undefined;

/** Everything that this device can draw. */
export function offeredEmoji(): Category[] {
  return offered ??= categories.map(({ name, emoji }) => ({ name, emoji: emoji.filter(canDraw) }));
}

/** Everything of it that fits a search. The first one is what a second colon would put in. */
export function searchOffered(typed: string): Emoji[] {
  return [...new Set([...emojiCalled(typed), ...searchEmoji(typed.replaceAll('_', ' '))])].filter(canDraw);
}

/**
 * Whether this device can draw an emoji. A system from before it shows an empty box. New emoji come
 * in sets, one with each version of Unicode, so the first of a set tells for all of them.
 */
export function canDraw({ since }: Emoji): boolean {
  if (since === undefined) return true;
  const known = drawn.get(since);
  if (known !== undefined) return known;
  const first = categories.flatMap(({ emoji }) => emoji).find((emoji) => emoji.since === since)!;
  const context = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  // A browser that keeps its drawings to itself cannot tell. Then nothing is left out.
  const can = !context || !hasColor(context, '\u{1f600}') || hasColor(context, first.text);
  drawn.set(since, can);
  return can;
}

/** Emoji have colors, and an empty box is as black as the text around it. Some browsers add a
 * little noise, so a hint of color does not count. */
function hasColor(context: CanvasRenderingContext2D, text: string): boolean {
  context.clearRect(0, 0, SIDE, SIDE);
  context.font = SIDE * 0.75 + 'px sans-serif';
  context.textBaseline = 'top';
  context.fillText(text, 0, 0);
  const { data } = context.getImageData(0, 0, SIDE, SIDE);
  for (let at = 0; at < data.length; at += 4) {
    const [red = 0, green = 0, blue = 0, alpha = 0] = data.subarray(at, at + 4);
    if (alpha > 200 && Math.max(red, green, blue) - Math.min(red, green, blue) > 60) return true;
  }
  return false;
}
