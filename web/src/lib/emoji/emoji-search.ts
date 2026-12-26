import { categories, type Emoji } from '@/generated/emoji';

/** An emoji with its words in lower case. */
interface Entry {
  emoji: Emoji;
  /** Its name first, and then its keywords. */
  phrases: string[];
  words: string[];
}

let entries: Entry[] | undefined;

/** Built with the first search, because most visits do without. */
function index(): Entry[] {
  return entries ??= categories.flatMap((category) => category.emoji).map((emoji) => {
    const phrases = [emoji.name, ...emoji.keywords.split('|')].filter(Boolean).map((phrase) => phrase.toLowerCase());
    return { emoji, phrases, words: phrases.flatMap(wordsOf) };
  });
}

/**
 * The same as `search` in the protocol crate, with the same order. Every word has to begin a word
 * of the name or the keywords. Emoji with exactly this name or keyword come first, then names that
 * start with it, then the rest, each in the order of the list.
 */
export function searchEmoji(query: string): Emoji[] {
  const text = query.trim().toLowerCase();
  const wanted = wordsOf(text);
  if (wanted.length === 0) return [];
  const exact: Emoji[] = [];
  const named: Emoji[] = [];
  const others: Emoji[] = [];
  for (const { emoji, phrases, words } of index()) {
    if (!wanted.every((start) => words.some((word) => word.startsWith(start)))) continue;
    (phrases.includes(text) ? exact : phrases[0]!.startsWith(text) ? named : others).push(emoji);
  }
  return [...exact, ...named, ...others];
}

/**
 * The emoji that a word stands for, such as "joy" in ":joy:". Its name counts most, and then its
 * keywords in their order. A word has no spaces, so "_" stands for one.
 */
export function emojiCalled(word: string): Emoji[] {
  const text = word.replaceAll('_', ' ').toLowerCase();
  return index().filter(({ phrases }) => phrases.includes(text))
    .sort((a, b) => a.phrases.indexOf(text) - b.phrases.indexOf(text)).map(({ emoji }) => emoji);
}

const wordsOf = (text: string) => text.split(/[^\p{Alphabetic}\p{N}]+/u).filter(Boolean);
