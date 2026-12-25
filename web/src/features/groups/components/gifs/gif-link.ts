/** A GIF as a link in a message. No server ever sees the part after `#`. It
 * holds the place of the picture before that has loaded, and describes it to
 * people who cannot see it. Without a size there is no title either. */
export interface GifLink {
  name: string;
  /** In pixels. */
  size?: { width: number; height: number };
  title: string;
}

const media = 'https://media.gifsnap.com/gifs/';
const parts = /^([\w-]{1,156}\.(?:gif|webp))(?:#(\d{1,4})x(\d{1,4})(?:-(.*))?)?$/;
const LARGEST = 4096;
const WORDS = 80;
/** One word of a title. Accents and vowel signs belong to the letter before them. */
const oneWord = /[\p{Alphabetic}\p{N}][\p{Alphabetic}\p{N}\p{M}]*/gu;

/** Reads one word of a message. Every GIF has exactly one link, the one that
 * `gifWord` writes, so all apps agree on what is one. The protocol crate has
 * the same rules, and `gif-links.json` its examples. */
export function gifLink(word: string): GifLink | undefined {
  if (!word.startsWith(media)) return;
  const found = parts.exec(word.slice(media.length));
  if (!found) return;
  const [, name = '', width, height, words = ''] = found;
  const size = width && height ? { width: Number(width), height: Number(height) } : undefined;
  if (size && (size.width > LARGEST || size.height > LARGEST || !size.width || !size.height)) return;
  let title: string;
  try { title = decodeURIComponent(words).replaceAll('-', ' '); } catch { return; }
  const link = { name, title, ...(size && { size }) };
  return gifWord(link) === word ? link : undefined;
}

export function gifWord({ name, size, title }: GifLink) {
  if (!size) return media + name;
  const words = Array.from((title.match(oneWord) ?? []).join('-')).slice(0, WORDS).join('').replace(/-$/, '');
  return media + name + '#' + size.width + 'x' + size.height + (words && '-' + encodeURIComponent(words));
}

/** What to call a GIF where there is no picture, and for a screen reader. */
export const gifLabel = (title: string) => title ? 'GIF: ' + title : 'GIF';

/** The title of a GIF whose link was cut off, such as in a quote, as far as it
 * goes. Nothing when it is another link. */
export function cutTitle(word: string) {
  if (!word.startsWith(media)) return media.startsWith(word) && word.length > 'https://media.'.length ? '' : undefined;
  for (let end = word.length; end > media.length; end--) {
    const link = gifLink(word.slice(0, end));
    if (link) return link.title;
  }
  return '';
}
