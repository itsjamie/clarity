import examples from '@/generated/gif-links.json';
import { cutTitle, gifLabel, gifLink, gifWord, type GifLink } from './gif-link';

/** The server's own examples give a size as a pair. */
const example = ({ name, size, title }: { name: string; size: number[] | null; title: string }): GifLink =>
  ({ name, title, ...(size && { size: { width: size[0]!, height: size[1]! } }) });

it('reads and writes links like the server', () => {
  expect(examples.read.length).toBeGreaterThan(20);
  for (const { word, link } of examples.read) {
    expect(gifLink(word), word).toEqual(link ? example(link) : undefined);
    if (link) expect(gifWord(example(link))).toBe(word);
  }
  for (const { word, link } of examples.written) {
    expect(gifWord(example(link))).toBe(word);
    expect(gifWord(gifLink(word)!)).toBe(word);
  }
});

it('takes a name only up to its longest', () => {
  const link = (letters: number) => 'https://media.gifsnap.com/gifs/' + 'a'.repeat(letters) + '.gif';
  expect(gifLink(link(156))).toEqual({ name: 'a'.repeat(156) + '.gif', title: '' });
  expect(gifLink(link(157))).toBeUndefined();
});

it('calls a GIF by its title', () => {
  expect(gifLabel('Happy cat waves')).toBe('GIF: Happy cat waves');
  expect(gifLabel('')).toBe('GIF');
});

it('reads as much of the title as a cut link still has', () => {
  const word = 'https://media.gifsnap.com/gifs/klipy_1.gif#498x281-Happy-caf%C3%A9-cat';
  const cut = (end: string) => cutTitle(word.slice(0, word.indexOf(end) + end.length));
  expect(cut('cat')).toBe('Happy café cat');
  expect(cut('%A9-')).toBe('Happy café');
  expect(cut('%C3%A')).toBe('Happy caf');
  expect(cut('Hap')).toBe('Hap');
  for (const end of ['281-', '498x', '#', '.gi', 'gifs/', 'media.gif']) expect(cut(end), end).toBe('');
  for (const other of ['https://media.', 'https://', 'https://media.example.org/gifs/a.gif', 'https://media.gifsnap.org/']) expect(cutTitle(other), other).toBeUndefined();
});
