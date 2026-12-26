/** The first letters of up to two words, or else the first sign. Someone known only by a friend
 * code gets its first two characters. */
export function initials(name: string): string {
  const trimmed = name.trim();
  if (/^clr-/iu.test(trimmed)) return trimmed.slice(4, 6).toUpperCase();
  const letters = trimmed.split(/\s+/u).flatMap(word => /^[\p{L}\p{N}]/u.exec(word) ?? []).slice(0, 2);
  // An emoji can be several characters long.
  const [sign] = new Intl.Segmenter().segment(trimmed);
  return letters.join('').toUpperCase() || (sign?.segment ?? '?');
}
