/** Letters that Unicode does not take apart into a letter and its accent. */
const LETTERS: Record<string, string> = { ø: 'o', ł: 'l', đ: 'd', ı: 'i', ß: 'ss', æ: 'ae', œ: 'oe' };

/** Small letters without accents, so that "kovacs" finds Kovács. */
export function fold(text: string): string {
  return text.toLowerCase().normalize('NFD').replace(/\p{M}/gu, '').replace(/[øłđıßæœ]/gu, letter => LETTERS[letter]!);
}

/** How well something fits what was typed, the best first. Words means that each
 * of them starts one in the label or the context, as in "crew general". Letters
 * means that the label has them in this order, which is a guess. */
const FIT = { whole: 0, start: 1, word: 2, inside: 3, words: 4, letters: 5 } as const;

const wordsOf = (text: string) => text.split(/[^\p{L}\p{N}]+/u).filter(Boolean);

/** Needle is folded and has no spaces around it. */
function fit(needle: string, label: string, context: string): number | undefined {
  if (label === needle) return FIT.whole;
  if (label.startsWith(needle)) return FIT.start;
  if (label.includes(needle)) {
    const starts = Array.from(label.matchAll(/[\p{L}\p{N}]+/gu), word => word.index);
    return starts.some(at => label.startsWith(needle, at)) ? FIT.word : FIT.inside;
  }
  const typed = wordsOf(needle);
  if (typed.length === 0) return undefined;
  const words = [...wordsOf(label), ...wordsOf(context)];
  if (typed.every(part => words.some(word => word.startsWith(part)))) return FIT.words;
  let at = -1;
  return Array.from(typed.join('')).every(letter => (at = label.indexOf(letter, at + 1)) >= 0) ? FIT.letters : undefined;
}

export interface Findable {
  label: string;
  context?: string;
  /** A friend code, which finds its person too. */
  code?: string;
  /** Other words that people look for it with. */
  also?: string;
}

/** The best matches first. Those that fit equally well keep their order.
 * Guesses only count when nothing really has the words in it: "studio" is the
 * group Studio North and not "Set up audio". */
export function found<Item extends Findable>(query: string, items: readonly Item[]): Item[] {
  // People write a channel or a person like this.
  const needle = fold(query.trim().replace(/^[#@]+/u, '')).trim();
  if (!needle) return [];
  const hits = items.flatMap(item => {
    const rank = item.code && fold(item.code) === needle ? FIT.whole
      : fit(needle, fold(item.label), fold((item.context ?? '') + ' ' + (item.also ?? '')));
    return rank === undefined ? [] : [{ rank, item }];
  }).sort((a, b) => a.rank - b.rank);
  const sure = hits.some(({ rank }) => rank < FIT.letters);
  return hits.filter(({ rank }) => !sure || rank < FIT.letters).map(({ item }) => item);
}
